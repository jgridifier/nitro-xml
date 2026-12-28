// SPDX-License-Identifier: MIT
//! Where the text of a shape goes: the room between its insets and inside its outline (#1480), and line heights (#1478).
mod common;

use common::{deck_with, inside, painted, sp, Painted};

const ORG_BOX: (i64, i64) = (914_400, 548_640);

fn round_rect(adj: &str) -> String {
    format!(r#"<a:prstGeom prst="roundRect">{adj}</a:prstGeom>"#)
}

fn label(text: &str) -> String {
    format!(
        r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1200"/><a:t>{text}</a:t></a:r></a:p>"#
    )
}

fn text_block(all: &[Painted]) -> &Painted {
    all.iter()
        .find(|e| e.attr("class") == Some("pptxv-text"))
        .expect("a text block")
}

/// The width the text of a box 96 px wide wraps at.
fn room(all: &[Painted]) -> f64 {
    let block = text_block(all);
    96.0 - block.px("padding-left") - block.px("padding-right")
}

#[test]
fn catches_the_corner_radius_of_the_file_ignored() {
    // Catches: `a:avLst` of a rounded rectangle not read: small corners drawn at PowerPoint's default radius, and their
    // text wrapped as if the corners took more room (#1480).
    let gd = |v: u32| format!(r#"<a:avLst><a:gd name="adj" fmla="val {v}"/></a:avLst>"#);
    let paint_adj = |adj: &str| {
        painted(&deck_with(&sp(
            2,
            "Box",
            &round_rect(adj),
            ORG_BOX,
            &label("Treasury"),
        )))
    };
    let paint = |v: u32| paint_adj(&gd(v));
    let radius = |all: &[Painted]| {
        all.iter()
            .find(|e| e.attr("data-shape-type") == Some("roundRect"))
            .expect("the box")
            .style("border-radius")
            .map(|r| r.trim_end_matches("px").parse::<f64>().expect("px"))
    };
    // The preset's own corners: the default insets take 9.6 px a side and the corners 2.8 px. "Treasury" is 55.4 px wide
    // in 12 pt Calibri, and 62.5 px in Arial.
    let preset = paint_adj("<a:avLst/>");
    assert!((room(&preset) - 71.1).abs() < 0.3, "{}", room(&preset));
    let square = paint(0);
    assert_eq!(radius(&square), None);
    assert!((room(&square) - 76.8).abs() < 0.01, "{}", room(&square));
    let small = paint(5_000);
    assert!((radius(&small).expect("a radius") - 2.9).abs() < 0.05);
    let pill = paint(50_000);
    assert!((radius(&pill).expect("a radius") - 29.0).abs() < 0.05);
    assert!(room(&pill) < room(&small), "{}", room(&pill));
}

#[test]
fn catches_a_bullet_or_the_box_font_making_lines_taller() {
    // Catches: #1478, a list marker in another font than its text ("•" in Arial before Calibri), or a paragraph in
    // another font than the box's first one, adding its own ascent to the line, so every bullet runs taller than in
    // PowerPoint and a dense box runs over what is below it.
    let bullet = r#"<a:pPr marL="171450" indent="-171450"><a:buFont typeface="Arial"/><a:buChar char="•"/></a:pPr>"#;
    let run = |face: &str, t: &str| {
        format!(
            r#"<a:r><a:rPr lang="en-US" sz="1300"><a:latin typeface="{face}"/></a:rPr><a:t>{t}</a:t></a:r>"#
        )
    };
    let paras = [
        format!("<a:p>{}</a:p>", run("Georgia", "Heading")),
        format!("<a:p>{bullet}{}</a:p>", run("Calibri", "Bullet")),
        format!(
            "<a:p>{}{}</a:p>",
            run("Calibri", "Mixed"),
            run("Arial", "faces")
        ),
    ]
    .concat();
    let all = painted(&deck_with(&sp(
        2,
        "Body",
        r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
        (5_486_400, 2_377_440),
        &paras,
    )));
    let block = text_block(&all);
    assert!(block
        .style("font-family")
        .expect("font")
        .contains("Georgia"));
    let lines: Vec<&Painted> = all
        .iter()
        .filter(|e| e.attr("class") == Some("pptxv-para"))
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0].style("font-family"),
        None,
        "the box's font already"
    );
    assert!(lines[1]
        .style("font-family")
        .is_some_and(|f| f.starts_with("\"Calibri\"")));
    assert_eq!(lines[2].style("font-family"), None, "no one font to take");
    let marker = inside(&all, lines[1].id)
        .into_iter()
        .find(|e| e.attr("data-pptx-bullet-marker").is_some())
        .expect("the marker");
    assert!(marker.style("font-family").expect("font").contains("Arial"));
    assert_eq!(marker.style("line-height"), Some("0"));
}
