// SPDX-License-Identifier: MIT
use super::*;

/// Half an em a letter: close to Calibri, and easy to check by hand.
fn half_em(size: f64) -> impl FnMut(&str) -> f64 {
    move |t: &str| t.chars().count() as f64 * size * 0.5
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

const REASONS: [&str; 5] = [
    "Price",
    "Missing features",
    "Consolidation",
    "Went out of business",
    "Other",
];

/// Each entry's box: left, top, right, bottom.
fn entry_boxes(plan: &LegendPlan, size: f64, key: f64) -> Vec<Area> {
    let mut width = half_em(size);
    plan.items
        .iter()
        .map(|i| {
            let w = i.lines.iter().map(|l| width(l)).fold(0.0, f64::max);
            let top = i.baseline - size * 0.8;
            let bottom = i.baseline + size * (0.2 + LINE * (i.lines.len() as f64 - 1.0));
            (i.x, top, i.x + key + w, bottom)
        })
        .collect()
}

fn apart(a: &Area, b: &Area) -> bool {
    a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1
}

#[test]
fn every_legend_entry_is_there_inside_the_chart_and_clear_of_the_next() {
    // Catches: a pie legend at 18 pt that ran off both sides of its square (one entry gone) or printed over itself.
    let labels = strings(&REASONS);
    let (size, key) = (24.0, 20.0);
    for position in ["b", "t", "r", "l", "tr"] {
        let area = (8.0, 40.0, 464.0, 430.0);
        let plan = legend_plan(
            &labels,
            position,
            area,
            LegendText::new(size, key),
            &mut half_em(size),
        );
        let mut seen: Vec<usize> = plan.items.iter().map(|i| i.index).collect();
        seen.sort_unstable();
        assert_eq!(seen, [0, 1, 2, 3, 4], "{position}");
        for i in &plan.items {
            assert_eq!(i.lines.join(" "), labels[i.index], "{position}: whole text");
        }
        let boxes = entry_boxes(&plan, size, key);
        for (i, b) in boxes.iter().enumerate() {
            assert!(
                b.0 >= area.0 && b.2 <= area.0 + area.2 + 0.01,
                "{position}: {b:?}"
            );
            assert!(
                b.1 >= area.1 && b.3 <= area.1 + area.3 + 0.01,
                "{position}: {b:?}"
            );
            assert!(boxes[..i].iter().all(|o| apart(o, b)), "{position}: {b:?}");
        }
        // The plot gives up at least what the legend draws on.
        let deep = match position {
            "b" | "t" => plan.bounds.3,
            _ => plan.bounds.2,
        };
        assert!(plan.reserve >= deep, "{position}: {plan:?}");
    }
}

#[test]
fn a_side_legend_breaks_long_names_and_leaves_most_of_the_chart_to_the_plot() {
    // Catches: one long series name taking half the chart, or being cut with an ellipsis.
    let labels = strings(&["Finance and company treasury operations", "Other"]);
    let plan = legend_plan(
        &labels,
        "r",
        (0.0, 0.0, 400.0, 300.0),
        LegendText::new(16.0, 14.0),
        &mut half_em(16.0),
    );
    assert!(plan.reserve <= 400.0 * LEGEND_SHARE + 24.0, "{plan:?}");
    assert!(plan.items[0].lines.len() > 1);
    assert_eq!(plan.items[0].lines.join(" "), labels[0]);
}

#[test]
fn category_labels_wrap_then_turn_then_thin_out_and_are_never_cut_for_width() {
    // Catches: month names cut to "Jan-…" in slots a little too narrow, and turned labels printed over each other.
    let size = 24.0;
    let plan = |labels: &[&str], pitch: f64, ask: CategoryAsk| {
        category_plan(
            &strings(labels),
            pitch,
            200.0,
            size,
            ask,
            &mut half_em(size),
        )
    };
    let flat = plan(&["Q1", "Q2", "Q3"], 60.0, CategoryAsk::default());
    assert_eq!((flat.angle, flat.step, flat.height), (0.0, 1, size * LINE));

    let wrapped = plan(
        &["North America", "Latin America"],
        100.0,
        CategoryAsk::default(),
    );
    assert_eq!(wrapped.angle, 0.0);
    assert_eq!(wrapped.lines[0], ["North", "America"]);
    assert_eq!(wrapped.height, 2.0 * size * LINE);

    let months = ["Jan-26", "Feb-26", "Mar-26", "Apr-26", "May-26", "Jun-26"];
    let turned = plan(&months, 41.0, CategoryAsk::default());
    assert_eq!((turned.angle, turned.step), (-45.0, 1));
    for (lines, month) in turned.lines.iter().zip(months) {
        assert_eq!(lines, &[month], "whole");
    }
    // Turned lines stand a text height apart.
    let gap =
        |p: &CategoryPlan, pitch: f64| pitch * p.step as f64 * p.angle.to_radians().sin().abs();
    assert!(gap(&turned, 41.0) >= size * 0.95);
    let thinned = plan(&months, 12.0, CategoryAsk::default());
    assert!(
        thinned.step > 1 && gap(&thinned, 12.0) >= size * 0.95,
        "{thinned:?}"
    );

    // The file's own rotation and skip win.
    let upright = plan(
        &months,
        41.0,
        CategoryAsk {
            angle: Some(0.0),
            ..Default::default()
        },
    );
    assert!(upright.angle == 0.0 && upright.step > 1, "{upright:?}");
    let asked = plan(
        &months,
        41.0,
        CategoryAsk {
            angle: Some(-90.0),
            skip: Some(2),
            ..Default::default()
        },
    );
    assert_eq!((asked.angle, asked.step), (-90.0, 2));
}

#[test]
fn labels_that_cover_each_other_move_and_the_rest_stay() {
    // Catches: "18.0" printed over "17.1" on neighbouring columns, a label pushed off the chart, and labels that were
    // clear moving anyway.
    let at = |x: f64, y: f64| LabelBox {
        x,
        y,
        w: 40.0,
        h: 20.0,
    };
    let area = (0.0, 0.0, 300.0, 200.0);
    let before = [
        at(50.0, 100.0),
        at(70.0, 103.0),
        at(200.0, 100.0),
        at(296.0, 5.0),
    ];
    let mut after = before;
    separate(&mut after, area);
    assert_eq!(after[0], before[0]);
    assert_eq!(after[2], before[2]);
    assert_eq!(after[1].x, before[1].x, "moved up or down only");
    assert!((after[1].y - after[0].y).abs() >= 19.5, "{after:?}");
    assert_eq!((after[3].x, after[3].y), (280.0, 10.0), "back inside");

    // No free place near by: left where it was, not dropped.
    let mut packed: Vec<LabelBox> = (0..60).map(|_| at(50.0, 100.0)).collect();
    separate(&mut packed, area);
    assert_eq!(packed.len(), 60);
    assert!(packed.iter().all(|b| b.y >= 10.0 && b.y <= 190.0));
}

#[test]
fn text_rotation_reads_the_file_and_leaves_automatic_to_the_chart() {
    // Catches: Office's -60000000 for "automatic" read as a turn of a thousand degrees.
    let turn = |rot: &str| {
        let xml = format!("<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><c:chart><c:plotArea/></c:chart><c:txPr><a:bodyPr{rot}/><a:p><a:pPr><a:defRPr/></a:pPr></a:p></c:txPr></c:chartSpace>");
        let space = nitro_xml_opc::chart::parse_chart_space_xml(&xml).chart_space;
        text_turn(space.tx_pr.as_ref())
    };
    assert_eq!(turn(" rot=\"-2700000\" vert=\"horz\""), Some(-45.0));
    assert_eq!(turn(" rot=\"0\""), Some(0.0));
    assert_eq!(turn(" rot=\"-60000000\""), None);
    assert_eq!(turn(""), None);
}

#[test]
fn words_are_as_wide_as_calibri_sets_them() {
    // Catches: "Category 1" taken for a quarter wider than it is, so PowerPoint's default chart turned its labels 45 degrees
    // where Office sets them flat, and its legend took a fifth more of the slide than its text.
    let em = |t: &str| words_width(t, 1.0, None);
    assert!((em("Category 1") - 4.378).abs() < 1e-9);
    assert!((em("Series 1") - 3.157).abs() < 1e-9);
    assert_eq!(words_width("Q1", 10.0, Some("Calibri")), 10.0 * em("Q1"));
    assert!(words_width("Q1", 10.0, Some("Arial")) > 10.0 * em("Q1"));
    assert_eq!(em("売上"), 2.0);
    // The default 16 cm chart: four categories at 18 pt.
    let labels = strings(&["Category 1", "Category 2", "Category 3", "Category 4"]);
    let plan = category_plan(
        &labels,
        115.0,
        190.0,
        24.0,
        CategoryAsk::default(),
        &mut |t| words_width(t, 24.0, None),
    );
    assert_eq!((plan.angle, plan.step), (0.0, 1));
    assert_eq!(plan.lines[0], ["Category 1"]);
}
