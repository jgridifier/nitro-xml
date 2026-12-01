// SPDX-License-Identifier: MIT
//! Standalone SVG slide renderer and font-substitution diagnostics (#745).
//!
//! Renders a [`SvgSlideScene`] (produced by format crates such as
//! `nitro-xml-pptx`) into a self-contained SVG document with `<text>` nodes,
//! embedded `data:` image URIs, vector shapes/gradients/tables, nested
//! chart/SmartArt SVGs, and explicit `diagnostics` for any missing fonts.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::chart::{esc, n};
use crate::font_substitution::resolve_font_with_diagnostics;
use crate::smartart::estimated_text_width;

/// Diagnostic code emitted when a requested non-generic font family is not
/// available in the headless render environment and falls back.
pub const DIAGNOSTIC_MISSING_FONT: &str = "font_substitution";

/// Options controlling standalone slide SVG rendering.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideSvgOptions {
    /// Font families known to be available in the target environment.
    ///
    /// When `None` (default headless mode), no external families are assumed
    /// installed, so every non-generic document font family is recorded in
    /// [`SlideSvgResult::diagnostics`] alongside its fallback stack.
    pub available_fonts: Option<Vec<String>>,
    /// Optional output SVG width in pixels (overrides scene width when set).
    pub width: Option<f64>,
    /// Optional output SVG height in pixels (overrides scene height when set).
    pub height: Option<f64>,
    /// Optional uniform scale factor applied when explicit width/height are omitted.
    pub scale: Option<f64>,
}

/// Diagnostic record produced during SVG slide rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideSvgDiagnostic {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
}

/// Output of [`render_scene_to_svg`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideSvgResult {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    pub diagnostics: Vec<SlideSvgDiagnostic>,
}

/// Color stop in an SVG linear gradient.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgGradientStop {
    /// Stop offset in percent `0.0..=100.0`.
    pub offset_pct: f64,
    pub color: String,
}

/// Linear gradient parsed from a CSS `linear-gradient(...)` or OOXML fill.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgGradient {
    /// CSS gradient angle in degrees (`0deg` = bottom-to-top, `90deg` = left-to-right).
    pub angle_deg: f64,
    pub stops: Vec<SvgGradientStop>,
}

/// Fill paint for a shape node.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum SvgFill {
    #[default]
    None,
    Solid(String),
    Gradient(SvgGradient),
    Image {
        href: String,
    },
}

/// Stroke specification for a shape node.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgStroke {
    pub color: String,
    pub width: f64,
    pub dash: Option<String>,
}

/// Geometry primitive for a shape or clip path.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum SvgGeometry {
    #[default]
    Rect,
    RoundRect {
        rx: f64,
    },
    Ellipse,
    /// SVG path `d` already in `(0..width, 0..height)` local coordinates.
    Path {
        d: String,
    },
    /// SVG path `d` in `(0..path_w, 0..path_h)` coordinates, scaled to box size.
    ScaledPath {
        d: String,
        path_w: f64,
        path_h: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgTextVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgTextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone)]
pub struct SvgTextRun {
    pub text: String,
    pub font_family: Option<String>,
    pub font_size_px: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: String,
    pub line_break: bool,
    pub baseline_shift: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct SvgTextParagraph {
    pub runs: Vec<SvgTextRun>,
    pub align: SvgTextAlign,
    pub line_height: f64,
    pub margin_left_px: f64,
    pub indent_px: f64,
    pub space_after_px: f64,
    pub bullet: Option<SvgTextRun>,
}

#[derive(Debug, Clone)]
pub struct SvgTextBody {
    pub v_align: SvgTextVAlign,
    pub inset_left: f64,
    pub inset_right: f64,
    pub inset_top: f64,
    pub inset_bottom: f64,
    pub wrap: bool,
    pub rotation_deg: Option<f64>,
    pub paragraphs: Vec<SvgTextParagraph>,
}

#[derive(Debug, Clone)]
pub struct SvgTableCellBorder {
    pub top: Option<(f64, String)>,
    pub right: Option<(f64, String)>,
    pub bottom: Option<(f64, String)>,
    pub left: Option<(f64, String)>,
}

#[derive(Debug, Clone)]
pub struct SvgTableCell {
    pub fill: Option<String>,
    pub border: SvgTableCellBorder,
    pub grid_span: u32,
    pub row_span: u32,
    pub h_merge: bool,
    pub v_merge: bool,
    pub text: Option<SvgTextBody>,
}

#[derive(Debug, Clone)]
pub struct SvgTableRow {
    pub height_px: Option<f64>,
    pub cells: Vec<SvgTableCell>,
}

#[derive(Debug, Clone)]
pub enum SvgSlideNode {
    Group {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rotation: Option<f64>,
        flip_h: bool,
        flip_v: bool,
        children: Vec<SvgSlideNode>,
    },
    Shape {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rotation: Option<f64>,
        flip_h: bool,
        flip_v: bool,
        geometry: SvgGeometry,
        fill: SvgFill,
        stroke: Option<SvgStroke>,
        opacity: f64,
        text: Option<SvgTextBody>,
    },
    Image {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rotation: Option<f64>,
        flip_h: bool,
        flip_v: bool,
        href: String,
        clip_geometry: Option<SvgGeometry>,
        fit_rect: Option<[f64; 8]>,
        opacity: f64,
    },
    Table {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        col_widths: Vec<f64>,
        rows: Vec<SvgTableRow>,
    },
    EmbeddedSvg {
        id: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        rotation: Option<f64>,
        flip_h: bool,
        flip_v: bool,
        svg_markup: String,
    },
}

/// Complete scene representation of one presentation slide.
#[derive(Debug, Clone, Default)]
pub struct SvgSlideScene {
    pub width: f64,
    pub height: f64,
    pub background_color: Option<String>,
    pub background_gradient: Option<SvgGradient>,
    pub background_image: Option<String>,
    pub nodes: Vec<SvgSlideNode>,
}

/// Parse a CSS `linear-gradient(<deg>deg, <color> <pct>%, ...)` into [`SvgGradient`].
pub fn parse_css_linear_gradient(css: &str) -> Option<SvgGradient> {
    let trimmed = css.trim();
    let inner = trimmed
        .strip_prefix("linear-gradient(")
        .and_then(|s| s.strip_suffix(')'))?;
    let mut parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }
    let first = parts.remove(0);
    let angle_deg = if let Some(deg) = first.trim().strip_suffix("deg") {
        deg.trim().parse::<f64>().ok()?
    } else {
        // Not a deg angle — push back and default to 180deg (top to bottom).
        parts.insert(0, first);
        180.0
    };
    let mut stops = Vec::with_capacity(parts.len());
    let total = parts.len().max(2);
    for (idx, part) in parts.iter().enumerate() {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        // Last whitespace token ending with '%' is the offset if present.
        let (color, offset_pct) = if let Some(space) = p.rfind(char::is_whitespace) {
            let maybe_pct = p[space + 1..].trim();
            if let Some(pct_str) = maybe_pct.strip_suffix('%') {
                if let Ok(pct) = pct_str.parse::<f64>() {
                    (p[..space].trim().to_owned(), pct.clamp(0.0, 100.0))
                } else {
                    (
                        p.to_owned(),
                        (idx as f64 / (total - 1) as f64) * 100.0,
                    )
                }
            } else {
                (
                    p.to_owned(),
                    (idx as f64 / (total - 1) as f64) * 100.0,
                )
            }
        } else {
            (
                p.to_owned(),
                (idx as f64 / (total - 1) as f64) * 100.0,
            )
        };
        if !color.is_empty() {
            stops.push(SvgGradientStop { offset_pct, color });
        }
    }
    if stops.is_empty() {
        None
    } else {
        Some(SvgGradient { angle_deg, stops })
    }
}

fn split_top_level_commas(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Render a [`SvgSlideScene`] into a standalone SVG document and collect any
/// missing-font diagnostics.
pub fn render_scene_to_svg(scene: &SvgSlideScene, options: &SlideSvgOptions) -> SlideSvgResult {
    let scene_w = if scene.width.is_finite() && scene.width > 0.0 {
        scene.width
    } else {
        1280.0
    };
    let scene_h = if scene.height.is_finite() && scene.height > 0.0 {
        scene.height
    } else {
        720.0
    };
    let scale = options.scale.filter(|s| s.is_finite() && *s > 0.0);
    let (out_w, out_h) = match (options.width, options.height, scale) {
        (Some(w), Some(h), _) if w > 0.0 && h > 0.0 => (w, h),
        (Some(w), None, _) if w > 0.0 => (w, (w * scene_h / scene_w).max(1.0)),
        (None, Some(h), _) if h > 0.0 => ((h * scene_w / scene_h).max(1.0), h),
        (_, _, Some(s)) => (scene_w * s, scene_h * s),
        _ => (scene_w, scene_h),
    };

    let mut ctx = SvgRenderCtx {
        defs: String::new(),
        body: String::new(),
        next_def_id: 0,
        available_fonts: options.available_fonts.as_deref(),
        diagnostics: Vec::new(),
        seen_missing_fonts: BTreeSet::new(),
    };

    // Background layer
    let bg_color = scene.background_color.as_deref().unwrap_or("#ffffff");
    let _ = writeln!(
        ctx.body,
        "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
        n(scene_w),
        n(scene_h),
        esc(bg_color)
    );
    if let Some(grad) = &scene.background_gradient {
        let gid = ctx.push_linear_gradient(grad);
        let _ = writeln!(
            ctx.body,
            "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"url(#{})\"/>",
            n(scene_w),
            n(scene_h),
            gid
        );
    }
    if let Some(bg_img) = &scene.background_image {
        let _ = writeln!(
            ctx.body,
            "<image x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" href=\"{}\" preserveAspectRatio=\"none\"/>",
            n(scene_w),
            n(scene_h),
            esc(bg_img)
        );
    }

    for node in &scene.nodes {
        ctx.render_node(node);
    }

    let mut svg = String::with_capacity(ctx.defs.len() + ctx.body.len() + 192);
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">",
        n(out_w),
        n(out_h),
        n(scene_w),
        n(scene_h)
    );
    if !ctx.defs.is_empty() {
        svg.push_str("<defs>");
        svg.push_str(&ctx.defs);
        svg.push_str("</defs>");
    }
    svg.push_str(&ctx.body);
    svg.push_str("</svg>");

    SlideSvgResult {
        svg,
        width: out_w,
        height: out_h,
        diagnostics: ctx.diagnostics,
    }
}

struct SvgRenderCtx<'a> {
    defs: String,
    body: String,
    next_def_id: usize,
    available_fonts: Option<&'a [String]>,
    diagnostics: Vec<SlideSvgDiagnostic>,
    seen_missing_fonts: BTreeSet<String>,
}

impl<'a> SvgRenderCtx<'a> {
    fn alloc_def_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_def_id);
        self.next_def_id += 1;
        id
    }

    fn resolve_font(&mut self, requested: Option<&str>, element_id: &str) -> String {
        let (stack, missing) = resolve_font_with_diagnostics(requested, self.available_fonts);
        if let Some((req, fallback)) = missing {
            let key = req.to_ascii_lowercase();
            if self.seen_missing_fonts.insert(key) {
                self.diagnostics.push(SlideSvgDiagnostic {
                    code: DIAGNOSTIC_MISSING_FONT.to_owned(),
                    message: format!("missing font '{req}'; substituted with '{fallback}'"),
                    requested_font: Some(req),
                    fallback_font: Some(fallback),
                    element_id: Some(element_id.to_owned()),
                });
            }
        }
        stack
    }

    fn push_linear_gradient(&mut self, grad: &SvgGradient) -> String {
        let id = self.alloc_def_id("grad");
        // CSS deg: 0deg is bottom->top, 90deg is left->right.
        let rad = (grad.angle_deg - 90.0).to_radians();
        let dx = rad.cos();
        let dy = rad.sin();
        let x1 = 50.0 - dx * 50.0;
        let y1 = 50.0 - dy * 50.0;
        let x2 = 50.0 + dx * 50.0;
        let y2 = 50.0 + dy * 50.0;
        let _ = write!(
            self.defs,
            "<linearGradient id=\"{id}\" x1=\"{}%\" y1=\"{}%\" x2=\"{}%\" y2=\"{}%\">",
            n(x1),
            n(y1),
            n(x2),
            n(y2)
        );
        for stop in &grad.stops {
            let _ = write!(
                self.defs,
                "<stop offset=\"{}%\" stop-color=\"{}\"/>",
                n(stop.offset_pct),
                esc(&stop.color)
            );
        }
        self.defs.push_str("</linearGradient>");
        id
    }

    fn push_image_pattern(&mut self, href: &str, w: f64, h: f64) -> String {
        let id = self.alloc_def_id("imgpat");
        let pw = w.max(1.0);
        let ph = h.max(1.0);
        let _ = write!(
            self.defs,
            "<pattern id=\"{id}\" patternUnits=\"objectBoundingBox\" width=\"1\" height=\"1\" viewBox=\"0 0 {} {}\"><image href=\"{}\" x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\"/></pattern>",
            n(pw),
            n(ph),
            esc(href),
            n(pw),
            n(ph)
        );
        id
    }

    fn push_clip_geometry(&mut self, geom: &SvgGeometry, w: f64, h: f64) -> Option<String> {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let id = self.alloc_def_id("clip");
        let shape_el = match geom {
            SvgGeometry::Rect => return None,
            SvgGeometry::RoundRect { rx } => format!(
                "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" rx=\"{}\" ry=\"{}\"/>",
                n(w),
                n(h),
                n(*rx),
                n(*rx)
            ),
            SvgGeometry::Ellipse => format!(
                "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\"/>",
                n(w / 2.0),
                n(h / 2.0),
                n(w / 2.0),
                n(h / 2.0)
            ),
            SvgGeometry::Path { d } => format!("<path d=\"{}\"/>", esc(d)),
            SvgGeometry::ScaledPath { d, path_w, path_h } => {
                if *path_w <= 0.0 || *path_h <= 0.0 {
                    return None;
                }
                let sx = w / path_w;
                let sy = h / path_h;
                format!(
                    "<path d=\"{}\" transform=\"scale({}, {})\"/>",
                    esc(d),
                    n(sx),
                    n(sy)
                )
            }
        };
        let _ = write!(self.defs, "<clipPath id=\"{id}\">{shape_el}</clipPath>");
        Some(id)
    }

    fn render_node(&mut self, node: &SvgSlideNode) {
        match node {
            SvgSlideNode::Group {
                id,
                x,
                y,
                width,
                height,
                rotation,
                flip_h,
                flip_v,
                children,
            } => {
                let transform = box_transform_attr(*x, *y, *width, *height, *rotation, *flip_h, *flip_v);
                let _ = write!(
                    self.body,
                    "<g data-element-id=\"{}\" transform=\"{transform}\">",
                    esc(id)
                );
                for child in children {
                    self.render_node(child);
                }
                self.body.push_str("</g>");
            }
            SvgSlideNode::Shape {
                id,
                x,
                y,
                width,
                height,
                rotation,
                flip_h,
                flip_v,
                geometry,
                fill,
                stroke,
                opacity,
                text,
            } => {
                let transform = box_transform_attr(*x, *y, *width, *height, *rotation, *flip_h, *flip_v);
                let opacity_attr = if (*opacity - 1.0).abs() > 0.001 {
                    format!(" opacity=\"{}\"", n(*opacity))
                } else {
                    String::new()
                };
                let _ = write!(
                    self.body,
                    "<g data-element-id=\"{}\" transform=\"{transform}\"{opacity_attr}>",
                    esc(id)
                );

                let fill_attr = match fill {
                    SvgFill::None => "none".to_owned(),
                    SvgFill::Solid(c) => esc(c),
                    SvgFill::Gradient(g) => format!("url(#{})", self.push_linear_gradient(g)),
                    SvgFill::Image { href } => {
                        format!("url(#{})", self.push_image_pattern(href, *width, *height))
                    }
                };
                let stroke_attrs = match stroke {
                    Some(st) if st.width > 0.0 => {
                        let mut s = format!(
                            " stroke=\"{}\" stroke-width=\"{}\"",
                            esc(&st.color),
                            n(st.width)
                        );
                        if let Some(dash) = st.dash.as_deref().and_then(svg_dasharray_for_preset) {
                            let _ = write!(s, " stroke-dasharray=\"{dash}\"");
                        }
                        s
                    }
                    _ => " stroke=\"none\"".to_owned(),
                };

                let has_visible_shape = *width > 0.0
                    && *height > 0.0
                    && (!matches!(fill, SvgFill::None) || stroke.as_ref().is_some_and(|s| s.width > 0.0));
                if has_visible_shape {
                    match geometry {
                        SvgGeometry::Rect => {
                            let _ = write!(
                                self.body,
                                "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"{fill_attr}\"{stroke_attrs}/>",
                                n(*width),
                                n(*height)
                            );
                        }
                        SvgGeometry::RoundRect { rx } => {
                            let _ = write!(
                                self.body,
                                "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" rx=\"{}\" ry=\"{}\" fill=\"{fill_attr}\"{stroke_attrs}/>",
                                n(*width),
                                n(*height),
                                n(*rx),
                                n(*rx)
                            );
                        }
                        SvgGeometry::Ellipse => {
                            let _ = write!(
                                self.body,
                                "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" fill=\"{fill_attr}\"{stroke_attrs}/>",
                                n(*width / 2.0),
                                n(*height / 2.0),
                                n(*width / 2.0),
                                n(*height / 2.0)
                            );
                        }
                        SvgGeometry::Path { d } => {
                            let _ = write!(
                                self.body,
                                "<path d=\"{}\" fill=\"{fill_attr}\"{stroke_attrs}/>",
                                esc(d)
                            );
                        }
                        SvgGeometry::ScaledPath { d, path_w, path_h } => {
                            if *path_w > 0.0 && *path_h > 0.0 {
                                let sx = *width / *path_w;
                                let sy = *height / *path_h;
                                let _ = write!(
                                    self.body,
                                    "<path d=\"{}\" transform=\"scale({}, {})\" fill=\"{fill_attr}\"{stroke_attrs}/>",
                                    esc(d),
                                    n(sx),
                                    n(sy)
                                );
                            }
                        }
                    }
                }

                if let Some(body) = text {
                    self.render_text_body(id, *width, *height, body);
                }

                self.body.push_str("</g>");
            }
            SvgSlideNode::Image {
                id,
                x,
                y,
                width,
                height,
                rotation,
                flip_h,
                flip_v,
                href,
                clip_geometry,
                fit_rect,
                opacity,
            } => {
                let transform = box_transform_attr(*x, *y, *width, *height, *rotation, *flip_h, *flip_v);
                let opacity_attr = if (*opacity - 1.0).abs() > 0.001 {
                    format!(" opacity=\"{}\"", n(*opacity))
                } else {
                    String::new()
                };
                let clip_id = clip_geometry
                    .as_ref()
                    .and_then(|g| self.push_clip_geometry(g, *width, *height));
                let crop_clip_id = if fit_rect.is_some() && *width > 0.0 && *height > 0.0 {
                    let cid = self.alloc_def_id("crop");
                    let _ = write!(
                        self.defs,
                        "<clipPath id=\"{cid}\"><rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\"/></clipPath>",
                        n(*width),
                        n(*height)
                    );
                    Some(cid)
                } else {
                    None
                };
                let active_clip = clip_id.or(crop_clip_id);
                let clip_attr = active_clip
                    .as_deref()
                    .map(|c| format!(" clip-path=\"url(#{c})\""))
                    .unwrap_or_default();

                let (img_x, img_y, img_w, img_h) = if let Some([cl, ct, cr, cb, fl, ft, fr, fb]) = fit_rect {
                    let crop_w = (1.0 - cl - cr).max(0.01);
                    let crop_h = (1.0 - ct - cb).max(0.01);
                    let fill_w = (1.0 - fl - fr).max(0.01);
                    let fill_h = (1.0 - ft - fb).max(0.01);
                    let iw = (*width * fill_w) / crop_w;
                    let ih = (*height * fill_h) / crop_h;
                    let ix = (*width * fl) - iw * cl;
                    let iy = (*height * ft) - ih * ct;
                    (ix, iy, iw, ih)
                } else {
                    (0.0, 0.0, *width, *height)
                };

                let _ = write!(
                    self.body,
                    "<g data-element-id=\"{}\" transform=\"{transform}\"{opacity_attr}{clip_attr}><image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" href=\"{}\" preserveAspectRatio=\"none\"/></g>",
                    esc(id),
                    n(img_x),
                    n(img_y),
                    n(img_w.max(0.0)),
                    n(img_h.max(0.0)),
                    esc(href)
                );
            }
            SvgSlideNode::Table {
                id,
                x,
                y,
                width,
                height,
                col_widths,
                rows,
            } => {
                self.render_table(id, *x, *y, *width, *height, col_widths, rows);
            }
            SvgSlideNode::EmbeddedSvg {
                id,
                x,
                y,
                width,
                height,
                rotation,
                flip_h,
                flip_v,
                svg_markup,
            } => {
                let transform = box_transform_attr(*x, *y, *width, *height, *rotation, *flip_h, *flip_v);
                let cleaned = strip_xml_decl(svg_markup);
                let _ = write!(
                    self.body,
                    "<g data-element-id=\"{}\" transform=\"{transform}\"><svg x=\"0\" y=\"0\" width=\"{}\" height=\"{}\">{}</svg></g>",
                    esc(id),
                    n((*width).max(1.0)),
                    n((*height).max(1.0)),
                    cleaned
                );
            }
        }
    }

    fn render_table(
        &mut self,
        id: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        col_widths: &[f64],
        rows: &[SvgTableRow],
    ) {
        let _ = write!(
            self.body,
            "<g data-element-id=\"{}\" transform=\"translate({}, {})\">",
            esc(id),
            n(x),
            n(y)
        );
        let col_count = col_widths
            .len()
            .max(rows.iter().map(|r| r.cells.len()).max().unwrap_or(1));
        let mut norm_cols: Vec<f64> = if col_widths.is_empty() {
            vec![1.0 / col_count.max(1) as f64; col_count.max(1)]
        } else {
            let sum: f64 = col_widths.iter().sum();
            if sum > 0.0 {
                col_widths.iter().map(|w| w / sum).collect()
            } else {
                vec![1.0 / col_widths.len() as f64; col_widths.len()]
            }
        };
        if norm_cols.is_empty() {
            norm_cols.push(1.0);
        }
        let mut col_x = Vec::with_capacity(norm_cols.len() + 1);
        let mut cx = 0.0;
        col_x.push(0.0);
        for frac in &norm_cols {
            cx += frac * width;
            col_x.push(cx);
        }

        let default_row_h = if rows.is_empty() {
            height
        } else {
            height / rows.len() as f64
        };
        let row_heights: Vec<f64> = rows
            .iter()
            .map(|r| r.height_px.filter(|h| *h > 0.0).unwrap_or(default_row_h))
            .collect();
        let mut row_y = Vec::with_capacity(row_heights.len() + 1);
        let mut cy = 0.0;
        row_y.push(0.0);
        for rh in &row_heights {
            cy += *rh;
            row_y.push(cy);
        }

        for (ri, row) in rows.iter().enumerate() {
            let y0 = row_y[ri];
            for (ci, cell) in row.cells.iter().enumerate() {
                if cell.h_merge || cell.v_merge {
                    continue;
                }
                let c_start = ci.min(norm_cols.len().saturating_sub(1));
                let c_end = (c_start + cell.grid_span.max(1) as usize).min(norm_cols.len());
                let r_end = (ri + cell.row_span.max(1) as usize).min(rows.len());
                let cell_x = col_x[c_start];
                let cell_w = (col_x[c_end] - cell_x).max(0.0);
                let cell_h = (row_y[r_end] - y0).max(0.0);

                if let Some(fill) = cell.fill.as_deref() {
                    let _ = write!(
                        self.body,
                        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
                        n(cell_x),
                        n(y0),
                        n(cell_w),
                        n(cell_h),
                        esc(fill)
                    );
                }

                let borders = [
                    (cell_x, y0, cell_x + cell_w, y0, &cell.border.top),
                    (
                        cell_x + cell_w,
                        y0,
                        cell_x + cell_w,
                        y0 + cell_h,
                        &cell.border.right,
                    ),
                    (
                        cell_x,
                        y0 + cell_h,
                        cell_x + cell_w,
                        y0 + cell_h,
                        &cell.border.bottom,
                    ),
                    (cell_x, y0, cell_x, y0 + cell_h, &cell.border.left),
                ];
                for (x1, y1, x2, y2, border) in borders {
                    if let Some((bw, bcolor)) = border {
                        if *bw > 0.0 {
                            let _ = write!(
                                self.body,
                                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\"/>",
                                n(x1),
                                n(y1),
                                n(x2),
                                n(y2),
                                esc(bcolor),
                                n(*bw)
                            );
                        }
                    }
                }

                if let Some(text) = &cell.text {
                    let cell_id = format!("{id}-r{ri}c{ci}");
                    let _ = write!(
                        self.body,
                        "<g transform=\"translate({}, {})\">",
                        n(cell_x),
                        n(y0)
                    );
                    self.render_text_body(&cell_id, cell_w, cell_h, text);
                    self.body.push_str("</g>");
                }
            }
        }
        self.body.push_str("</g>");
    }

    fn render_text_body(&mut self, element_id: &str, box_w: f64, box_h: f64, body: &SvgTextBody) {
        if body.paragraphs.is_empty() {
            return;
        }
        let avail_w = (box_w - body.inset_left - body.inset_right).max(0.0);
        let avail_h = (box_h - body.inset_top - body.inset_bottom).max(0.0);

        struct VisualLine<'b> {
            align: SvgTextAlign,
            x_offset: f64,
            font_size: f64,
            line_h: f64,
            space_after: f64,
            runs: Vec<(&'b SvgTextRun, String)>,
        }

        let mut lines: Vec<VisualLine<'_>> = Vec::new();
        for para in &body.paragraphs {
            let mut para_runs: Vec<(&SvgTextRun, String)> = Vec::new();
            if let Some(bullet) = &para.bullet {
                if !bullet.text.is_empty() {
                    para_runs.push((bullet, format!("{} ", bullet.text)));
                }
            }
            for run in &para.runs {
                if run.line_break {
                    let line_fs = max_line_font_size(&para_runs);
                    lines.push(VisualLine {
                        align: para.align,
                        x_offset: para.margin_left_px + para.indent_px,
                        font_size: line_fs,
                        line_h: line_fs * para.line_height,
                        space_after: 0.0,
                        runs: std::mem::take(&mut para_runs),
                    });
                } else if !run.text.is_empty() {
                    para_runs.push((run, run.text.clone()));
                }
            }

            if !para_runs.is_empty() {
                let wrap_limit = if body.wrap && avail_w > 1.0 {
                    (avail_w - para.margin_left_px).max(16.0)
                } else {
                    f64::INFINITY
                };
                let wrapped = wrap_styled_runs(&para_runs, wrap_limit);
                let line_count = wrapped.len();
                for (idx, line_runs) in wrapped.into_iter().enumerate() {
                    let line_fs = max_line_font_size(&line_runs);
                    let x_off = if idx == 0 {
                        para.margin_left_px + para.indent_px
                    } else {
                        para.margin_left_px
                    };
                    lines.push(VisualLine {
                        align: para.align,
                        x_offset: x_off,
                        font_size: line_fs,
                        line_h: line_fs * para.line_height,
                        space_after: if idx + 1 == line_count {
                            para.space_after_px
                        } else {
                            0.0
                        },
                        runs: line_runs,
                    });
                }
            } else if lines.is_empty() || para.runs.is_empty() {
                let line_fs = 18.0;
                lines.push(VisualLine {
                    align: para.align,
                    x_offset: para.margin_left_px,
                    font_size: line_fs,
                    line_h: line_fs * para.line_height,
                    space_after: para.space_after_px,
                    runs: Vec::new(),
                });
            }
        }

        if lines.iter().all(|l| l.runs.is_empty()) {
            return;
        }

        let total_text_h: f64 = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let gap = if i + 1 < lines.len() { l.space_after } else { 0.0 };
                l.line_h + gap
            })
            .sum();

        let start_y = match body.v_align {
            SvgTextVAlign::Top => body.inset_top,
            SvgTextVAlign::Middle if box_h > 0.0 => {
                body.inset_top + ((avail_h - total_text_h) / 2.0).max(0.0)
            }
            SvgTextVAlign::Bottom if box_h > 0.0 => {
                body.inset_top + (avail_h - total_text_h).max(0.0)
            }
            _ => body.inset_top,
        };

        let rot_open = if let Some(deg) = body.rotation_deg.filter(|d| d.abs() > 0.01) {
            let cx = box_w / 2.0;
            let cy = box_h / 2.0;
            let _ = write!(
                self.body,
                "<g transform=\"rotate({}, {}, {})\">",
                n(deg),
                n(cx),
                n(cy)
            );
            true
        } else {
            false
        };

        let mut cur_y = start_y;
        for line in lines {
            // Baseline sits roughly 0.85em below line top so text stays inside the box.
            let baseline_y = cur_y + line.font_size * 0.85;
            cur_y += line.line_h + line.space_after;
            if line.runs.is_empty() {
                continue;
            }
            let (anchor, anchor_x) = match line.align {
                SvgTextAlign::Center if box_w > 0.0 => (
                    Some("middle"),
                    body.inset_left + avail_w / 2.0,
                ),
                SvgTextAlign::Right if box_w > 0.0 => (
                    Some("end"),
                    body.inset_left + avail_w,
                ),
                _ => (None, body.inset_left + line.x_offset),
            };
            let anchor_attr = anchor
                .map(|a| format!(" text-anchor=\"{a}\""))
                .unwrap_or_default();
            let _ = write!(
                self.body,
                "<text x=\"{}\" y=\"{}\"{anchor_attr}>",
                n(anchor_x),
                n(baseline_y)
            );
            for (run, txt) in line.runs {
                let family = self.resolve_font(run.font_family.as_deref(), element_id);
                let mut attrs = format!(
                    "font-family=\"{}\" font-size=\"{}\" fill=\"{}\"",
                    esc(&family),
                    n(run.font_size_px),
                    esc(&run.color)
                );
                if run.bold {
                    attrs.push_str(" font-weight=\"700\"");
                }
                if run.italic {
                    attrs.push_str(" font-style=\"italic\"");
                }
                match (run.underline, run.strike) {
                    (true, true) => attrs.push_str(" text-decoration=\"underline line-through\""),
                    (true, false) => attrs.push_str(" text-decoration=\"underline\""),
                    (false, true) => attrs.push_str(" text-decoration=\"line-through\""),
                    (false, false) => {}
                }
                if let Some(shift) = run.baseline_shift {
                    let _ = write!(attrs, " baseline-shift=\"{shift}\"");
                }
                let _ = write!(self.body, "<tspan {attrs}>{}</tspan>", esc(&txt));
            }
            self.body.push_str("</text>");
        }

        if rot_open {
            self.body.push_str("</g>");
        }
    }
}

fn max_line_font_size(runs: &[(&SvgTextRun, String)]) -> f64 {
    runs.iter()
        .map(|(r, _)| r.font_size_px)
        .fold(0.0_f64, f64::max)
        .max(12.0)
}

fn wrap_styled_runs<'b>(
    runs: &[(&'b SvgTextRun, String)],
    max_width: f64,
) -> Vec<Vec<(&'b SvgTextRun, String)>> {
    if !max_width.is_finite() {
        return vec![runs.to_vec()];
    }
    let mut lines: Vec<Vec<(&'b SvgTextRun, String)>> = Vec::new();
    let mut cur_line: Vec<(&'b SvgTextRun, String)> = Vec::new();
    let mut cur_w = 0.0;

    for (run, text) in runs {
        let words = split_preserving_spaces(text);
        for tok in words {
            let tok_w = estimated_text_width(&tok, run.font_size_px);
            let is_space = tok.chars().all(char::is_whitespace);
            if !cur_line.is_empty() && !is_space && cur_w + tok_w > max_width {
                trim_trailing_space(&mut cur_line);
                if !cur_line.is_empty() {
                    lines.push(std::mem::take(&mut cur_line));
                }
                cur_w = 0.0;
            }
            if cur_line.is_empty() && is_space {
                continue;
            }
            if let Some((last_run, last_txt)) = cur_line.last_mut() {
                if std::ptr::eq(*last_run, *run) {
                    last_txt.push_str(&tok);
                    cur_w += tok_w;
                    continue;
                }
            }
            cur_line.push((run, tok));
            cur_w += tok_w;
        }
    }
    if !cur_line.is_empty() {
        lines.push(cur_line);
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

fn split_preserving_spaces(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_space = false;
    for ch in text.chars() {
        let ws = ch.is_whitespace();
        if cur.is_empty() {
            in_space = ws;
            cur.push(ch);
        } else if ws == in_space {
            cur.push(ch);
        } else {
            tokens.push(std::mem::take(&mut cur));
            in_space = ws;
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn trim_trailing_space(line: &mut Vec<(&SvgTextRun, String)>) {
    while let Some((_, txt)) = line.last_mut() {
        let trimmed = txt.trim_end();
        if trimmed.is_empty() {
            line.pop();
        } else {
            *txt = trimmed.to_owned();
            break;
        }
    }
}

fn box_transform_attr(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    rotation: Option<f64>,
    flip_h: bool,
    flip_v: bool,
) -> String {
    let mut parts = vec![format!("translate({}, {})", n(x), n(y))];
    let cx = width / 2.0;
    let cy = height / 2.0;
    if let Some(rot) = rotation.filter(|r| r.abs() > 0.01) {
        parts.push(format!("rotate({}, {}, {})", n(rot), n(cx), n(cy)));
    }
    if flip_h || flip_v {
        let sx = if flip_h { -1.0 } else { 1.0 };
        let sy = if flip_v { -1.0 } else { 1.0 };
        parts.push(format!(
            "translate({}, {}) scale({}, {}) translate({}, {})",
            n(cx),
            n(cy),
            n(sx),
            n(sy),
            n(-cx),
            n(-cy)
        ));
    }
    parts.join(" ")
}

fn svg_dasharray_for_preset(preset: &str) -> Option<&'static str> {
    match preset {
        "solid" | "" => None,
        "dot" | "sysDot" => Some("2 3"),
        "dash" | "sysDash" => Some("6 4"),
        "lgDash" => Some("10 4"),
        "dashDot" | "sysDashDot" => Some("6 3 2 3"),
        "lgDashDot" => Some("10 3 2 3"),
        "lgDashDotDot" | "sysDashDotDot" => Some("10 3 2 3 2 3"),
        _ => Some("6 4"),
    }
}

fn strip_xml_decl(markup: &str) -> &str {
    let trimmed = markup.trim();
    if let Some(rest) = trimmed.strip_prefix("<?xml") {
        if let Some(end) = rest.find("?>") {
            return rest[end + 2..].trim_start();
        }
    }
    trimmed
}

/// Normalise SVG text for deterministic golden comparisons (collapse inter-tag
/// whitespace and normalise CRLF).
pub fn normalize_svg(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut between_tags = false;
    for ch in svg.replace("\r\n", "\n").chars() {
        match ch {
            '<' => {
                while out.ends_with([' ', '\n', '\t']) && between_tags {
                    out.pop();
                }
                between_tags = false;
                out.push('<');
            }
            '>' => {
                between_tags = true;
                out.push('>');
            }
            ' ' | '\n' | '\t' if between_tags => {
                // Skip pure formatting whitespace between tags.
            }
            _ => {
                between_tags = false;
                out.push(ch);
            }
        }
    }
    out.trim().to_owned()
}
