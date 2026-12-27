// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/chart/render/render-space.ts

use std::collections::HashMap;

use nitro_xml_opc::chart::ChartSpace;

use super::built_in_text_style::{
    effective_built_in_chart_style, effective_built_in_chart_style_from_space,
};
use super::chart_appearance::{
    overlay_authored_axis_sp_pr, overlay_authored_tx_pr_appearance, overlay_chart_space_sp_pr,
    overlay_live_text, overlay_plot_area_sp_pr,
};
use super::chart_auto_title::apply_with_auto_title;
use super::chart_colors::chart_color_scheme;
use super::chart_picture_fill::resolve_chart_picture_fills;
use super::chart_title_text::chart_title_text;
use super::chart_view::{chart_summary_view, LiveHost};
use super::drawing_color_css::drawing_color_css;
use super::style_resolve::ResolvedChartStyleEntry;
use super::summary::ChartSummaryType;
use super::summary_from_space::chart_summary_from_space;
use super::svg::render_chart_svg;
use super::svg_text_metrics::ChartSvgMeasureOptions;
use super::theme_palette::chart_theme_palette;
use nitro_xml_opc::drawingml::{
    resolve_drawing_color, HslRounding, ResolveOptions, TransformOrder,
};

pub const DRAWN_CHART_TYPES: &[ChartSummaryType] = &[
    ChartSummaryType::Bar,
    ChartSummaryType::Column,
    ChartSummaryType::Line,
    ChartSummaryType::Area,
    ChartSummaryType::Pie,
    ChartSummaryType::Doughnut,
    ChartSummaryType::Scatter,
    ChartSummaryType::Radar,
];

#[derive(Clone, Default)]
pub struct ChartThemeFonts {
    pub major: Option<String>,
    pub minor: Option<String>,
}

pub struct RenderChartSpaceOptions<'a> {
    pub width: u32,
    pub height: u32,
    pub measure: ChartSvgMeasureOptions<'a>,
    pub theme_colors: Option<Vec<String>>,
    pub theme_fonts: ChartThemeFonts,
    pub chart_images: HashMap<String, String>,
    pub picture_id_prefix: String,
    /// UI-layer bar3D extrusion; off for S1 oracle parity.
    pub bar3d_extrusion: bool,
    /// Picture pattern fills from chart blips; off for S1 oracle parity.
    pub picture_fills: bool,
    pub color_palette: Option<i32>,
    pub docx_chart_chrome: bool,
    /// Prefer `c14:style` / `c:style` from the chart space over the S1 default (102).
    pub use_space_style: bool,
    pub axis_font_size_pt: Option<f64>,
    pub legend_font_size_pt: Option<f64>,
    pub title_font_size_pt: Option<f64>,
    pub span_blanks: bool,
    /// Draw what the ported painter leaves out ([`super::live`]); off for S1 oracle parity.
    pub live_plots: bool,
}

pub fn chart_space_kind(space: &ChartSpace) -> (Option<ChartSummaryType>, bool) {
    if space.plot_area.groups.is_empty() {
        return (None, false);
    }
    let summary = chart_summary_from_space(space);
    let drawn = DRAWN_CHART_TYPES.contains(&summary.chart_type);
    (Some(summary.chart_type), drawn)
}

pub fn render_chart_space_svg(
    space: &ChartSpace,
    options: &mut RenderChartSpaceOptions<'_>,
) -> String {
    let live = options.live_plots && super::live::draws(space);
    let mut summary = if live {
        super::live::summary(space)
    } else {
        chart_summary_from_space(space)
    };
    // Color palette / authored style id are docx print chrome; S1 oracle stays style 102.
    if options.docx_chart_chrome {
        if let Some(palette) = options.color_palette {
            summary.color_palette = Some(palette);
        }
    }
    let theme = chart_theme_palette(
        options.theme_colors.clone(),
        options.theme_fonts.major.as_deref(),
        options.theme_fonts.minor.as_deref(),
    );
    let built_in_style = if options.docx_chart_chrome || options.use_space_style {
        effective_built_in_chart_style_from_space(space.style, space.c14_style)
    } else {
        effective_built_in_chart_style()
    };
    let mut view = chart_summary_view(&summary, &theme, built_in_style);
    if options.axis_font_size_pt.is_some()
        || options.legend_font_size_pt.is_some()
        || options.title_font_size_pt.is_some()
    {
        let appearance = view.appearance.get_or_insert_with(Default::default);
        if let Some(pt) = options.axis_font_size_pt {
            for part in ["valueAxis", "categoryAxis"] {
                appearance.entry(part.to_string()).or_default().font_size = Some(pt);
            }
        }
        if let Some(pt) = options.legend_font_size_pt {
            appearance
                .entry("legend".to_string())
                .or_default()
                .font_size = Some(pt);
        }
        if let Some(pt) = options.title_font_size_pt {
            appearance.entry("title".to_string()).or_default().font_size = Some(pt);
        }
    }
    view.view3_d = space.view3_d.clone();
    view.bar3d_extrusion = options.bar3d_extrusion;
    view.span_blanks = options.span_blanks;
    // UI-layer withAutoTitle (chart-auto-title.ts) — only when P9 bar3d is on.
    let named = summary.series.first().is_some_and(|s| s.name.is_some());
    if options.bar3d_extrusion || (options.live_plots && named) {
        apply_with_auto_title(&mut view, space.auto_title_deleted);
    }
    let scheme = chart_color_scheme(&theme);
    let resolve = |color: &nitro_xml_opc::drawingml::DrawingColor| {
        let resolve_opts = ResolveOptions {
            transform_order: TransformOrder::Document,
            hsl_rounding: HslRounding::HalfDown,
        };
        drawing_color_css(resolve_drawing_color(color, Some(&scheme), Some(resolve_opts)).as_ref())
    };
    // Live xlsx (`use_space_style`) and docx chrome merge authored c:spPr (chart /
    // plot borders on poi-dataValidationTableRange). Bare S1 oracle dumps must stay
    // style-102 only so `chart_render_svg` matches upstream `renderChartSpaceSvg`.
    if options.docx_chart_chrome || options.use_space_style || options.bar3d_extrusion {
        let appearance = view.appearance.get_or_insert_with(Default::default);
        if options.docx_chart_chrome || options.use_space_style {
            overlay_chart_space_sp_pr(appearance, space, &resolve);
            overlay_plot_area_sp_pr(appearance, space, &resolve);
        }
        if options.docx_chart_chrome || options.bar3d_extrusion {
            overlay_authored_tx_pr_appearance(appearance, space, &resolve);
            overlay_authored_axis_sp_pr(appearance, space, &resolve);
        }
    }
    if options.live_plots {
        overlay_live_text(
            view.appearance.get_or_insert_with(Default::default),
            space,
            &resolve,
        );
        // The ported view draws what it counts as drawn; the live painter adds bubbles.
        view.supported |= live;
    }
    view.picture_fills_enabled = options.picture_fills;
    view.picture_fills = if options.picture_fills {
        resolve_chart_picture_fills(space, &options.chart_images)
    } else {
        super::chart_picture_fill::ChartPictureFills::default()
    };
    view.picture_prefix = options.picture_id_prefix.clone();
    let title_appearance = view
        .appearance
        .as_ref()
        .and_then(|a| a.get("title"))
        .map(|e| ResolvedChartStyleEntry {
            font_size: e.font_size,
            bold: e.bold,
            italic: e.italic,
            underline: e.underline,
            color: e.color.clone(),
            line_color: e.line_color.clone(),
            line_width: e.line_width,
            fill_color: e.fill_color.clone(),
            labels_visible: e.labels_visible,
        });
    if options.bar3d_extrusion {
        view.category_label_offset = space
            .plot_area
            .axes
            .iter()
            .find(|a| a.kind == "catAx" || a.kind == "dateAx")
            .and_then(|a| a.label_offset)
            .unwrap_or(100.0);
    }
    if let Some(title) = &space.title {
        view.title_overlay = title.overlay.unwrap_or(false);
        // Rich `c:tx/c:rich` titles are docx print chrome; bare S1 uses plain `chart.title` only.
        if options.docx_chart_chrome {
            view.title_text =
                chart_title_text(&summary, title, title_appearance.as_ref(), &resolve);
        }
    }
    if options.live_plots {
        let legend = space.legend.as_ref();
        view.legend_overlay = legend.is_some_and(|l| l.overlay == Some(true));
        let sized = |t: Option<&nitro_xml_opc::chart::ChartTextBody>| {
            t.and_then(|t| {
                t.body
                    .paragraphs
                    .first()?
                    .default_properties
                    .as_ref()?
                    .size_pt
            })
            .is_some()
        };
        view.live_host = LiveHost {
            on: true,
            legend_deleted: legend
                .map(|l| {
                    l.entries
                        .iter()
                        .filter(|e| e.deleted == Some(true))
                        .filter_map(|e| usize::try_from(e.index?).ok())
                        .collect()
                })
                .unwrap_or_default(),
            legend_layout: legend.and_then(|l| Some(l.layout.as_ref()?.manual.clone())),
            legend_sized: sized(space.tx_pr.as_ref())
                || sized(legend.and_then(|l| l.tx_pr.as_ref())),
            spare: None,
        };
        if let Some(names) = super::live::category_names(space, &view.categories) {
            view.categories = names;
        }
        if live {
            view.live = Some(super::live::plan(space, &view, &resolve));
        } else if super::live::can_draw(space) {
            view.live_host.spare = Some(super::live::plan(space, &view, &resolve));
        }
    }
    render_chart_svg(&view, options.width, options.height, &mut options.measure)
}
