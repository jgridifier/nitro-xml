// SPDX-License-Identifier: MIT
//! D4 chart adapter → `nitro-xml-render::chart` (S1).

use nitro_xml_opc::chart::ChartSpace;
use nitro_xml_render::chart::{
    probe_chart_space_measures, ChartSvgOptions, ChartThemeFonts, RenderChartSpaceOptions,
    DEFAULT_THEME_COLORS, THEME_SLOTS,
};
use nitro_xml_render::measure::MeasureBatch;
use nitro_xml_render::{CommandBuffer, StringTable};
use serde_json::Value;

/// Build chart SVG options from the document theme catalog (upstream `themeCatalogColorScheme`).
pub fn chart_svg_options(theme: Option<&Value>, measure_widths: &[f64]) -> ChartSvgOptions {
    ChartSvgOptions {
        measure_widths: measure_widths.to_vec(),
        theme_colors: theme_color_vector(theme),
        theme_fonts: chart_theme_fonts(theme),
        docx_chart_chrome: true,
        live_plots: true,
        ..Default::default()
    }
}

fn theme_color_vector(theme: Option<&Value>) -> Option<Vec<String>> {
    let theme = theme?;
    let colors = theme.get("colors")?.as_object()?;
    let vec = THEME_SLOTS
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            colors
                .get(*slot)
                .and_then(|v| v.as_str())
                .map(|s| s.trim_start_matches('#').to_uppercase())
                .or_else(|| DEFAULT_THEME_COLORS.get(i).map(|s| s.to_string()))
                .unwrap_or_else(|| "000000".to_string())
        })
        .collect();
    Some(vec)
}

fn chart_theme_fonts(theme: Option<&Value>) -> ChartThemeFonts {
    let latin = |role: &str| {
        theme
            .and_then(|t| t.get("fonts"))
            .and_then(|f| f.get(role))
            .and_then(|r| r.get("latin"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    ChartThemeFonts {
        major: latin("major"),
        minor: latin("minor"),
    }
}

/// SVG for one chart, without clearing the frame buffer (`paint_chart_space` calls `begin`).
pub fn docx_chart_svg(
    space: &ChartSpace,
    width: u32,
    height: u32,
    measure_widths: &[f64],
    theme: Option<&Value>,
    color_palette: Option<i32>,
) -> String {
    let mut svg = chart_svg_options(theme, measure_widths);
    svg.color_palette = color_palette;
    nitro_xml_render::chart::render_chart_space_svg(
        space,
        &RenderChartSpaceOptions { width, height, svg },
    )
}

/// Queue measure probes for one embedded chart (same order as [`docx_chart_svg`] with widths).
pub fn probe_docx_chart_measures(
    space: &ChartSpace,
    width: u32,
    height: u32,
    batch: &mut MeasureBatch,
    intern: &mut dyn FnMut(&str) -> u32,
) {
    probe_chart_space_measures(space, width, height, batch, intern);
}

pub fn paint_docx_chart(
    space: &ChartSpace,
    width: u32,
    height: u32,
    buffer: &mut CommandBuffer,
    measure: &mut MeasureBatch,
    parent_id: u32,
    strings: &mut StringTable,
    theme: Option<&Value>,
) {
    let widths = if measure.widths.is_empty() {
        Vec::new()
    } else {
        let w = measure.widths.clone();
        measure.widths.clear();
        w
    };
    let svg = docx_chart_svg(space, width, height, &widths, theme, None);
    let markup_id = strings.intern(&svg);
    // Do not `buffer.begin()` — Print Layout embeds the chart in an existing frame.
    buffer.set_inner_markup(parent_id, markup_id);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use nitro_xml_opc::chart::parse_chart_space_xml;
    use nitro_xml_render::measure::MeasureBatch;

    use super::{chart_svg_options, docx_chart_svg, probe_docx_chart_measures};
    use crate::body::read_package;

    #[test]
    fn chart_probe_queues_canvas_measure_requests() {
        // Catches: docx print charts painted with empty measure_widths (estimated label metrics vs canvas).
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-61745.docx");
        let listing = std::process::Command::new("unzip")
            .args(["-Z1", root.to_str().unwrap()])
            .output()
            .expect("unzip");
        let part = listing
            .stdout
            .split(|&b| b == b'\n')
            .map(|line| std::str::from_utf8(line).unwrap_or(""))
            .find(|p| p.contains("/charts/") && p.ends_with(".xml"))
            .expect("chart part");
        let xml = std::process::Command::new("unzip")
            .args(["-p", root.to_str().unwrap(), part])
            .output()
            .expect("unzip -p")
            .stdout;
        let xml = String::from_utf8_lossy(&xml);
        let space = parse_chart_space_xml(&xml).chart_space;
        let mut batch = MeasureBatch::new();
        let mut strings = std::collections::HashMap::<String, u32>::new();
        let mut next = 1u32;
        let mut intern = |s: &str| -> u32 {
            if let Some(id) = strings.get(s) {
                return *id;
            }
            let id = next;
            next += 1;
            strings.insert(s.to_string(), id);
            id
        };
        probe_docx_chart_measures(&space, 480, 320, &mut batch, &mut intern);
        assert!(
            !batch.is_empty(),
            "expected chart SVG paint to queue measureText probes"
        );
        let estimated = docx_chart_svg(&space, 480, 320, &[], None, None);
        let widths: Vec<f64> = vec![42.0; batch.len()];
        let measured = docx_chart_svg(&space, 480, 320, &widths, None, None);
        assert_ne!(
            estimated, measured,
            "canvas widths should change chart label layout vs estimates"
        );
    }

    #[test]
    fn a_chart_in_a_document_draws_every_group_axis_and_label() {
        // Catches: Word pages drawing only the columns of a column and line chart, with no second axis, no data labels, no
        // axis title, and the bounds and dates of its axes left out (#1106 to #1111).
        let ser = |i: usize, values: [f64; 2], extra: &str| {
            format!(
                "<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/>{extra}<c:cat><c:numRef><c:f>A</c:f><c:numCache><c:formatCode>mmm-yy</c:formatCode><c:ptCount val=\"2\"/><c:pt idx=\"0\"><c:v>45292</c:v></c:pt><c:pt idx=\"1\"><c:v>45323</c:v></c:pt></c:numCache></c:numRef></c:cat><c:val><c:numLit><c:ptCount val=\"2\"/><c:pt idx=\"0\"><c:v>{}</c:v></c:pt><c:pt idx=\"1\"><c:v>{}</c:v></c:pt></c:numLit></c:val></c:ser>",
                values[0], values[1]
            )
        };
        let axis = |kind: &str, id: u32, cross: u32, rest: &str| {
            format!("<c:{kind}><c:axId val=\"{id}\"/><c:scaling>{rest}<c:crossAx val=\"{cross}\"/></c:{kind}>")
        };
        let title = "</c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/><c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Tonnes</a:t></a:r></a:p></c:rich></c:tx></c:title>";
        let xml = format!(
            "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><c:chart><c:autoTitleDeleted val=\"1\"/><c:plotArea><c:layout/><c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart><c:lineChart><c:grouping val=\"standard\"/>{}<c:axId val=\"3\"/><c:axId val=\"4\"/></c:lineChart>{}{}{}{}</c:plotArea></c:chart></c:chartSpace>",
            ser(0, [12.0, 17.0], "<c:dLbls><c:showVal val=\"1\"/></c:dLbls>"),
            ser(1, [410.0, 520.0], ""),
            axis("catAx", 1, 2, "</c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/>"),
            axis("valAx", 2, 1, &format!("<c:max val=\"24\"/>{title}")),
            axis("catAx", 3, 4, "</c:scaling><c:delete val=\"1\"/><c:axPos val=\"b\"/>"),
            axis("valAx", 4, 3, "</c:scaling><c:delete val=\"0\"/><c:axPos val=\"r\"/><c:crosses val=\"max\"/>"),
        );
        let space = parse_chart_space_xml(&xml).chart_space;
        let svg = docx_chart_svg(&space, 480, 320, &[], None, None);
        for (text, what) in [
            ("17", "a data label"),
            ("24", "the bound of the first axis"),
            ("600", "the second axis"),
            ("Tonnes", "the title of the axis"),
            ("Feb-24", "a date"),
        ] {
            assert!(svg.contains(&format!(">{text}</text>")), "{what}: {svg}");
        }
        assert!(svg.contains("stroke-linejoin"), "the line: {svg}");
        let _ = nitro_xml_opc::opc::notices::take_notices();
        nitro_xml_render::chart::note_undrawn_shared("word/charts/chart1.xml", &space);
        let notices = nitro_xml_opc::opc::notices::take_notices();
        assert!(notices.is_empty(), "nothing is left out: {notices:?}");
    }

    #[test]
    fn poi_61745_chart_svg_uses_document_theme_accent1() {
        // Catches: print chart SVG using Office default accent1 (4472C4) instead of the document theme (5B9BD5).
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-61745.docx");
        let bytes = std::fs::read(&path).expect("fixture");
        let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        let loaded = read_package(leaked).expect("open");
        let theme = loaded.model.theme.as_ref();
        let colors = chart_svg_options(theme, &[])
            .theme_colors
            .expect("theme colors");
        assert_eq!(colors[4], "5B9BD5", "accent1 slot");
        let listing = std::process::Command::new("unzip")
            .args(["-Z1", path.to_str().unwrap()])
            .output()
            .expect("unzip");
        let part = listing
            .stdout
            .split(|&b| b == b'\n')
            .map(|line| std::str::from_utf8(line).unwrap_or(""))
            .find(|p| p.contains("/charts/") && p.ends_with(".xml"))
            .expect("chart part");
        let xml = std::process::Command::new("unzip")
            .args(["-p", path.to_str().unwrap(), part])
            .output()
            .expect("unzip -p")
            .stdout;
        let xml = String::from_utf8_lossy(&xml);
        let space = parse_chart_space_xml(&xml).chart_space;
        let svg = docx_chart_svg(&space, 480, 320, &[], theme, None);
        assert!(
            svg.contains("5B9BD5") || svg.contains("#5B9BD5"),
            "expected document theme blue in chart SVG"
        );
        assert!(
            !svg.contains("4472C4") && !svg.contains("#4472C4"),
            "default Office accent1 should not appear when document theme is wired"
        );
    }
}

#[cfg(test)]
mod chrome_gate_tests {
    use super::docx_chart_svg;
    use nitro_xml_opc::chart::parse_chart_space_xml;
    use std::path::PathBuf;

    #[test]
    fn docx_chrome_emits_rich_title_runs() {
        // Catches: docx_chart_chrome false path used for print, regressing poi-chartex pixel parity.
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-chartex.docx");
        let xml = std::process::Command::new("unzip")
            .args(["-p", root.to_str().unwrap(), "word/charts/chart1.xml"])
            .output()
            .expect("unzip");
        let space = parse_chart_space_xml(std::str::from_utf8(&xml.stdout).unwrap()).chart_space;
        let svg = docx_chart_svg(&space, 480, 320, &[], None, None);
        assert!(
            svg.contains("data-chart-title-run"),
            "expected rich title runs under docx chrome, got: {}",
            &svg[..svg.len().min(200)]
        );
    }
}
