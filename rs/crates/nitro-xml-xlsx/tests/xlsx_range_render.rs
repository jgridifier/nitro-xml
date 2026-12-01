// SPDX-License-Identifier: MIT
//! Headless range render (#746). Goldens live in `tests/golden/`; regenerate with
//! `UPDATE_GOLDEN=1 cargo test -p nitro-xml-xlsx --test xlsx_range_render` and review the diff.

use std::path::PathBuf;

use nitro_xml_xlsx::{render_range, RenderError, RenderRangeOptions, RenderTarget};

const SAMPLE: &[u8] = include_bytes!("../../../../demo/samples/sample.xlsx");
const STYLED: &[u8] = include_bytes!("fixtures/range_render.xlsx");

fn render(bytes: &[u8], sheet: Option<&str>, range: &str, to: RenderTarget) -> String {
    render_range(bytes, &RenderRangeOptions { sheet, range, to }).expect("render")
}

fn golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).expect("write golden");
    }
    let expected =
        std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {name}"));
    assert_eq!(expected, actual, "golden {name} differs");
}

#[test]
fn sample_a1_j20_goldens() {
    // Catches: range render drifting from the grid view model (widths, text, gridlines).
    golden(
        "sample_a1_j20.svg",
        &render(SAMPLE, None, "A1:J20", RenderTarget::Svg),
    );
    golden(
        "sample_a1_j20.html",
        &render(SAMPLE, None, "A1:J20", RenderTarget::Html),
    );
}

#[test]
fn styled_fixture_goldens_cover_fills_formats_merges() {
    // Catches: fills, number formats or merged cells being dropped by the static render.
    let svg = render(STYLED, Some("Styled"), "A1:E5", RenderTarget::Svg);
    let html = render(STYLED, Some("Styled"), "A1:E5", RenderTarget::Html);
    golden("styled_a1_e5.svg", &svg);
    golden("styled_a1_e5.html", &html);
    assert!(html.contains("background-color:#1F4E78"), "header fill");
    assert!(html.contains("background-color:#FFF2CC"), "pattern fill");
    assert!(html.contains(">1,234.50</td>"), "#,##0.00 number format");
    assert!(html.contains(">25.6%</td>"), "percent number format");
    assert!(
        html.contains("colspan=\"2\"") && html.contains("rowspan=\"2\""),
        "merge C1:D2"
    );
    assert!(html.contains("border-bottom:3px solid"), "thick border");
    assert!(svg.contains("fill=\"#1F4E78\""));
}

#[test]
fn html_escapes_text_and_has_no_script_or_handlers() {
    // Catches: cell text `<script>` reaching the HTML/SVG output unescaped (XSS in email previews).
    for to in [RenderTarget::Html, RenderTarget::Svg] {
        let out = render(STYLED, Some("Styled"), "A1:E5", to);
        assert!(out.contains("&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;q&quot;"));
        let lower = out.to_ascii_lowercase();
        assert!(!lower.contains("<script"));
        assert!(!lower.contains("javascript:"));
        for attr in [
            " onclick=",
            " onload=",
            " onerror=",
            " onmouseover=",
            " href=",
        ] {
            assert!(!lower.contains(attr), "{attr}");
        }
    }
}

#[test]
fn range_over_100k_cells_rejects() {
    // Catches: an unbounded range allocating a huge DOM/SVG.
    let err = render_range(
        SAMPLE,
        &RenderRangeOptions {
            sheet: None,
            range: "A1:Z4001",
            to: RenderTarget::Html,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, RenderError::RANGE_TOO_LARGE);
    assert_eq!(err.code, "render_range_too_large");
    // Exactly at the limit is accepted by the range check (A1:CV1000 = 100 * 1000 cells).
    let ok = render_range(
        SAMPLE,
        &RenderRangeOptions {
            sheet: None,
            range: "A1:CV1000",
            to: RenderTarget::Html,
        },
    );
    assert!(ok.is_ok());
}

#[test]
fn bad_inputs_carry_codes() {
    // Catches: failures collapsing into a generic error without a stable code.
    let e = |sheet, range| {
        render_range(
            STYLED,
            &RenderRangeOptions {
                sheet,
                range,
                to: RenderTarget::Svg,
            },
        )
        .unwrap_err()
        .code
    };
    assert_eq!(e(None, "not-a-range"), "render_invalid_range");
    assert_eq!(e(Some("Nope"), "A1:B2"), "render_sheet_not_found");
    assert_eq!(
        RenderTarget::parse("png").unwrap_err().code,
        "render_unsupported_target"
    );
    assert_eq!(
        render_range(
            b"not a zip",
            &RenderRangeOptions {
                sheet: None,
                range: "A1",
                to: RenderTarget::Svg
            }
        )
        .unwrap_err()
        .code,
        "render_open_failed"
    );
}
