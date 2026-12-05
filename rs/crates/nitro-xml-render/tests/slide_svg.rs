// SPDX-License-Identifier: MIT
//! Slide -> standalone SVG golden, text/image, and missing-font diagnostics tests (#745).

use std::path::Path;

use nitro_xml_opc::drawingml::emu_to_pixels;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};
use nitro_xml_render::slide_svg::{
    normalize_svg, render_scene_to_svg, SlideSvgOptions, SvgFill, SvgGeometry, SvgSlideNode,
    SvgSlideScene, SvgTextAlign, SvgTextBody, SvgTextParagraph, SvgTextRun, SvgTextVAlign,
    DIAGNOSTIC_MISSING_FONT,
};

const DEFAULT_INSET_LR: f64 = 91440.0 / 9525.0;
const DEFAULT_INSET_TB: f64 = 45720.0 / 9525.0;

fn attr<'a>(el: &'a Element, name: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|a| a.local == name)
        .map(|a| a.value.as_str())
}

fn child_local<'a>(el: &'a Element, local: &str, namespace: &str) -> Option<&'a Element> {
    el.children.iter().find_map(|n| match n {
        Node::Element(c) if c.local == local && c.ns.as_deref() == Some(namespace) => Some(c),
        _ => None,
    })
}

fn children_local<'a>(el: &'a Element, local: &str, namespace: &str) -> Vec<&'a Element> {
    el.children
        .iter()
        .filter_map(|n| match n {
            Node::Element(c) if c.local == local && c.ns.as_deref() == Some(namespace) => Some(c),
            _ => None,
        })
        .collect()
}

fn parse_sample_slide1_scene(bytes: &[u8]) -> SvgSlideScene {
    let mut pkg = Package::open(bytes).expect("open pptx package");
    let pres_xml = pkg
        .text("ppt/presentation.xml")
        .expect("read presentation.xml")
        .expect("presentation.xml")
        .to_owned();
    let pres_doc = parse_xml_str(&pres_xml).expect("parse presentation.xml");
    let sld_sz = child_local(&pres_doc.root, "sldSz", ns::P).expect("p:sldSz");
    let width = attr(sld_sz, "cx")
        .and_then(|v| v.parse::<i64>().ok())
        .map(emu_to_pixels)
        .unwrap_or(1280.0);
    let height = attr(sld_sz, "cy")
        .and_then(|v| v.parse::<i64>().ok())
        .map(emu_to_pixels)
        .unwrap_or(720.0);

    let slide_xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read slide1.xml")
        .expect("slide1.xml")
        .to_owned();
    let slide_doc = parse_xml_str(&slide_xml).expect("parse slide1.xml");
    let c_sld = child_local(&slide_doc.root, "cSld", ns::P).expect("p:cSld");
    let sp_tree = child_local(c_sld, "spTree", ns::P).expect("p:spTree");

    let mut nodes = Vec::new();
    for (idx, sp) in children_local(sp_tree, "sp", ns::P).into_iter().enumerate() {
        let nv_sp_pr = child_local(sp, "nvSpPr", ns::P);
        let c_nv_pr = nv_sp_pr.and_then(|n| child_local(n, "cNvPr", ns::P));
        let id = c_nv_pr
            .and_then(|c| attr(c, "id"))
            .map(|sid| format!("ppt/slides/slide1.xml-shape-{idx}-{sid}"))
            .unwrap_or_else(|| format!("ppt/slides/slide1.xml-shape-{idx}"));

        let sp_pr = child_local(sp, "spPr", ns::P);
        let xfrm = sp_pr.and_then(|p| child_local(p, "xfrm", ns::A));
        let off = xfrm.and_then(|x| child_local(x, "off", ns::A));
        let ext = xfrm.and_then(|x| child_local(x, "ext", ns::A));
        let x = off
            .and_then(|o| attr(o, "x"))
            .and_then(|v| v.parse::<i64>().ok())
            .map(emu_to_pixels)
            .unwrap_or(0.0);
        let y = off
            .and_then(|o| attr(o, "y"))
            .and_then(|v| v.parse::<i64>().ok())
            .map(emu_to_pixels)
            .unwrap_or(0.0);
        let w = ext
            .and_then(|e| attr(e, "cx"))
            .and_then(|v| v.parse::<i64>().ok())
            .map(emu_to_pixels)
            .unwrap_or(0.0);
        let h = ext
            .and_then(|e| attr(e, "cy"))
            .and_then(|v| v.parse::<i64>().ok())
            .map(emu_to_pixels)
            .unwrap_or(0.0);

        let mut paragraphs = Vec::new();
        if let Some(tx_body) = child_local(sp, "txBody", ns::P) {
            for p in children_local(tx_body, "p", ns::A) {
                let mut runs = Vec::new();
                for r in children_local(p, "r", ns::A) {
                    let text = child_local(r, "t", ns::A)
                        .map(|t| t.text_content())
                        .unwrap_or_default();
                    if text.is_empty() {
                        continue;
                    }
                    let r_pr = child_local(r, "rPr", ns::A);
                    let font_family = r_pr
                        .and_then(|rp| child_local(rp, "latin", ns::A))
                        .and_then(|l| attr(l, "typeface"))
                        .map(str::to_owned);
                    let font_size_px = r_pr
                        .and_then(|rp| attr(rp, "sz"))
                        .and_then(|s| s.parse::<f64>().ok())
                        .map(|hundredths| (hundredths / 100.0) * (96.0 / 72.0))
                        .unwrap_or(24.0);
                    runs.push(SvgTextRun {
                        text,
                        font_family,
                        font_size_px,
                        bold: false,
                        italic: false,
                        underline: false,
                        strike: false,
                        color: "#000000".to_owned(),
                        line_break: false,
                        baseline_shift: None,
                    });
                }
                if !runs.is_empty() {
                    paragraphs.push(SvgTextParagraph {
                        runs,
                        align: SvgTextAlign::Left,
                        line_height: 1.2,
                        margin_left_px: 0.0,
                        indent_px: 0.0,
                        space_after_px: 0.0,
                        bullet: None,
                    });
                }
            }
        }

        nodes.push(SvgSlideNode::Shape {
            id: format!("ppt/slides/slide1.xml-shape-{idx}"),
            x,
            y,
            width: w,
            height: h,
            rotation: None,
            flip_h: false,
            flip_v: false,
            geometry: SvgGeometry::Rect,
            fill: SvgFill::None,
            stroke: None,
            opacity: 1.0,
            text: (!paragraphs.is_empty()).then_some(SvgTextBody {
                v_align: SvgTextVAlign::Top,
                inset_left: DEFAULT_INSET_LR,
                inset_right: DEFAULT_INSET_LR,
                inset_top: DEFAULT_INSET_TB,
                inset_bottom: DEFAULT_INSET_TB,
                wrap: true,
                rotation_deg: None,
                paragraphs,
            }),
        });
        let _ = id;
    }

    SvgSlideScene {
        width,
        height,
        background_color: Some("#FFFFFF".to_owned()),
        background_gradient: None,
        background_image: None,
        nodes,
    }
}

#[test]
fn sample_pptx_slide_1_matches_golden_svg() {
    // Catches: regressions in standalone SVG structure, <text> emission, or normalization for sample.pptx slide 1.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let bytes = std::fs::read(root.join("demo/samples/sample.pptx")).expect("read sample.pptx");
    let scene = parse_sample_slide1_scene(&bytes);
    let result = render_scene_to_svg(&scene, &SlideSvgOptions::default());

    assert!(result.svg.contains("<text"), "expected <text> element");
    assert!(result.svg.contains("Slide 1"), "expected Slide 1 text");

    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/sample_slide1.svg");
    let golden = std::fs::read_to_string(&golden_path).expect("read golden sample_slide1.svg");
    assert_eq!(
        normalize_svg(&result.svg),
        normalize_svg(&golden),
        "normalized SVG differs from golden {}",
        golden_path.display()
    );
}

#[test]
fn images_render_as_data_uris_and_missing_fonts_emit_diagnostics() {
    // Catches: images omitting data URIs or missing fonts being silently substituted without diagnostics.
    let data_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let scene = SvgSlideScene {
        width: 1280.0,
        height: 720.0,
        background_color: Some("#FFFFFF".to_owned()),
        background_gradient: None,
        background_image: None,
        nodes: vec![
            SvgSlideNode::Image {
                id: "pic-1".to_owned(),
                x: 40.0,
                y: 40.0,
                width: 200.0,
                height: 150.0,
                rotation: None,
                flip_h: false,
                flip_v: false,
                href: data_uri.to_owned(),
                clip_geometry: None,
                fit_rect: None,
                opacity: 1.0,
            },
            SvgSlideNode::Shape {
                id: "sp-font".to_owned(),
                x: 40.0,
                y: 220.0,
                width: 400.0,
                height: 80.0,
                rotation: None,
                flip_h: false,
                flip_v: false,
                geometry: SvgGeometry::Rect,
                fill: SvgFill::None,
                stroke: None,
                opacity: 1.0,
                text: Some(SvgTextBody {
                    v_align: SvgTextVAlign::Top,
                    inset_left: 8.0,
                    inset_right: 8.0,
                    inset_top: 4.0,
                    inset_bottom: 4.0,
                    wrap: true,
                    rotation_deg: None,
                    paragraphs: vec![SvgTextParagraph {
                        runs: vec![
                            SvgTextRun {
                                text: "Missing face ".to_owned(),
                                font_family: Some("UninstalledFancyFont".to_owned()),
                                font_size_px: 20.0,
                                bold: false,
                                italic: false,
                                underline: false,
                                strike: false,
                                color: "#111111".to_owned(),
                                line_break: false,
                                baseline_shift: None,
                            },
                            SvgTextRun {
                                text: "Available face".to_owned(),
                                font_family: Some("Arial".to_owned()),
                                font_size_px: 20.0,
                                bold: false,
                                italic: false,
                                underline: false,
                                strike: false,
                                color: "#111111".to_owned(),
                                line_break: false,
                                baseline_shift: None,
                            },
                        ],
                        align: SvgTextAlign::Left,
                        line_height: 1.2,
                        margin_left_px: 0.0,
                        indent_px: 0.0,
                        space_after_px: 0.0,
                        bullet: None,
                    }],
                }),
            },
        ],
    };

    let res = render_scene_to_svg(
        &scene,
        &SlideSvgOptions {
            available_fonts: Some(vec!["Arial".to_owned()]),
            ..Default::default()
        },
    );
    assert!(
        res.svg.contains(&format!("href=\"{data_uri}\"")),
        "expected image data URI in SVG: {}",
        res.svg
    );
    assert!(res.svg.contains("<text "), "expected <text> in SVG");
    assert_eq!(
        res.diagnostics.len(),
        1,
        "diagnostics={:?}",
        res.diagnostics
    );
    assert_eq!(res.diagnostics[0].code, DIAGNOSTIC_MISSING_FONT);
    assert_eq!(
        res.diagnostics[0].requested_font.as_deref(),
        Some("UninstalledFancyFont")
    );
    assert!(
        res.diagnostics[0].fallback_font.is_some(),
        "expected fallback font in diagnostic"
    );
}
