// SPDX-License-Identifier: MIT
//! Tell the host which plot groups and axes the shared chart painter leaves out.

use nitro_xml_opc::chart::{
    ChartDataLabelOptions, ChartDataLabels, ChartGroupKind, ChartParseIssue, ChartPlotGroup,
    ChartSpace,
};
use nitro_xml_opc::opc::notices::{note, Notice};

/// What the painter does not draw of `space`: every plot group after the first (the line half of a
/// bar+line combo) and every value axis the first group is not plotted on. `None` when nothing is
/// left out.
pub fn undrawn_plot_message(space: &ChartSpace) -> Option<String> {
    let groups = &space.plot_area.groups;
    let first = groups.first()?;
    let mut left_out: Vec<String> = groups
        .iter()
        .skip(1)
        .map(|g| format!("{} ({} series)", g.element, g.series.len()))
        .collect();
    let secondary_axes = space
        .plot_area
        .axes
        .iter()
        .filter(|a| a.kind == "val")
        .filter(|a| {
            a.id.is_some_and(|id| !first.axis_ids.contains(&(id as i64)))
        })
        .count();
    if secondary_axes > 0 {
        left_out.push(format!("{secondary_axes} secondary value axis"));
    }
    if left_out.is_empty() {
        return None;
    }
    Some(format!(
        "only the first plot group ({}) is drawn; not drawn: {}.",
        first.element,
        left_out.join(", ")
    ))
}

/// Record a notice for `part` when [`undrawn_plot_message`] finds anything. Never changes the SVG.
pub fn note_undrawn_plot(part: &str, space: &ChartSpace) {
    if let Some(message) = undrawn_plot_message(space) {
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: format!("Chart {part}: {message}"),
        });
    }
}

/// The axis options the shared painter ignores on the axes of `space`'s first plot group, as
/// upstream's S1 painter does (`chart-value-axis.ts` scales from the data alone, and
/// `chart-svg-cartesian.ts` draws its major gridlines and no axis title unconditionally). `None`
/// when no option is set or the first group has no cartesian axes the painter draws.
pub fn undrawn_axis_options_message(space: &ChartSpace) -> Option<String> {
    let first = space.plot_area.groups.first()?;
    if !matches!(
        first.kind,
        ChartGroupKind::Bar | ChartGroupKind::Line | ChartGroupKind::Area | ChartGroupKind::Scatter
    ) {
        return None;
    }
    let mut left_out: Vec<&str> = Vec::new();
    let mut add = |what: &'static str| {
        if !left_out.contains(&what) {
            left_out.push(what);
        }
    };
    for axis in space
        .plot_area
        .axes
        .iter()
        .filter(|a| a.id.is_some_and(|id| first.axis_ids.contains(&(id as i64))))
    {
        let value = axis.kind == "val";
        if value && (axis.scaling.min.is_some() || axis.scaling.max.is_some()) {
            add("axis minimum and maximum");
        }
        if value && axis.major_unit.is_some() {
            add("major unit");
        }
        if value && axis.scaling.log_base.is_some() {
            add("logarithmic scale");
        }
        if value && axis.display_units.is_some() {
            add("display units");
        }
        if value && !axis.major_gridlines {
            add("major gridlines turned off");
        }
        if value && axis.minor_gridlines {
            add("minor gridlines");
        }
        if axis.deleted == Some(true) {
            add("deleted axis");
        }
        if axis.scaling.orientation.as_deref() == Some("maxMin") {
            add("reversed axis order");
        }
        if axis.crosses_at.is_some() || matches!(axis.crosses.as_deref(), Some("max" | "min")) {
            add("axis crossing");
        }
        if axis.title.is_some() {
            add("axis title");
        }
    }
    if left_out.is_empty() {
        return None;
    }
    Some(format!(
        "axis options are not drawn (the shared chart painter scales the value axis from the data and always draws major gridlines): {}.",
        left_out.join(", ")
    ))
}

/// Record a notice for `part` when [`undrawn_axis_options_message`] finds anything. Never changes
/// the SVG.
pub fn note_undrawn_axis_options(part: &str, space: &ChartSpace) {
    if let Some(message) = undrawn_axis_options_message(space) {
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: format!("Chart {part}: {message}"),
        });
    }
}

/// The notices of a chart that a live host (`live_plots`) paints with the shared painter: what stays out when the live
/// plot area draws it, else what the ported painter leaves out (its axis options are [`note_undrawn_axis_options`]'s to
/// tell: PowerPoint's viewer never listed them, as its upstream does not).
pub fn note_undrawn_shared(part: &str, space: &ChartSpace) {
    if !super::live::draws(space) {
        note_undrawn_plot(part, space);
        note_undrawn_data_labels(part, space);
        return;
    }
    let mut left_out: Vec<&str> = Vec::new();
    for axis in space.plot_area.axes.iter().filter(|a| a.kind == "val") {
        for (set, what) in [
            (axis.scaling.log_base.is_some(), "logarithmic scale"),
            (axis.display_units.is_some(), "display units"),
            (axis.minor_gridlines, "minor gridlines"),
            (axis.crosses_at.is_some(), "axis crossing"),
            (
                axis.scaling.orientation.as_deref() == Some("maxMin"),
                "reversed value axis",
            ),
        ] {
            if set && !left_out.contains(&what) {
                left_out.push(what);
            }
        }
    }
    if !left_out.is_empty() {
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: format!(
                "Chart {part}: axis options are not drawn: {}.",
                left_out.join(", ")
            ),
        });
    }
}

/// Whether the group's data labels show anything, as pptx's `style.hasDataLabels` reads it
/// (`PptxHandlerRuntimePresentationProps`, `chart-data-labels-visibility.ts`): the group-level
/// `c:dLbls` decides first (`c:delete` turns them off, a `show*` flag on the group or on one
/// of its `c:dLbl` points turns them on), and a group that says neither defers to its series.
pub fn group_shows_data_labels(group: &ChartPlotGroup) -> bool {
    let shows = |labels: &ChartDataLabels| {
        let flags = |o: &ChartDataLabelOptions| {
            o.deleted != Some(true)
                && [
                    o.show_value,
                    o.show_category_name,
                    o.show_series_name,
                    o.show_percent,
                    o.show_bubble_size,
                ]
                .contains(&Some(true))
        };
        labels.options.deleted != Some(true)
            && (flags(&labels.options) || labels.labels.iter().any(|l| flags(&l.options)))
    };
    if let Some(labels) = &group.data_labels {
        if labels.options.deleted == Some(true) {
            // Explicit group-level delete: only a series can still switch labels on.
        } else if shows(labels) {
            return true;
        }
    }
    group
        .series
        .iter()
        .any(|s| s.data_labels.as_ref().is_some_and(shows))
}

/// Record a notice when the first plot group shows data labels and the shared painter drew the
/// chart: it draws no labels, as upstream's S1 painter does not. Never changes the SVG.
pub fn note_undrawn_data_labels(part: &str, space: &ChartSpace) {
    if space
        .plot_area
        .groups
        .first()
        .is_some_and(group_shows_data_labels)
    {
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: format!(
                "Chart {part}: data labels are not drawn (this chart is drawn by the shared chart painter, which has no data labels)."
            ),
        });
    }
}

/// Record one notice per distinct not-modelled element the parser reported in `part`, from the
/// `CHART_ELEMENT_NOT_MODELLED` issues: `Chart {part}: {element} is not drawn.`. An issue whose
/// element cannot be read keeps its own message, so nothing left out goes unreported. Never changes
/// the SVG.
pub fn note_unmodelled_elements(part: &str, issues: &[ChartParseIssue]) {
    let mut noted: Vec<String> = Vec::new();
    for issue in issues
        .iter()
        .filter(|i| i.code == "CHART_ELEMENT_NOT_MODELLED")
        .filter(|i| !drawn_anyway(&i.message))
    {
        let message = match unmodelled_element(&issue.message) {
            Some(element) => format!("Chart {part}: {element} is not drawn."),
            None => format!("Chart {part}: {}", issue.message),
        };
        if noted.contains(&message) {
            continue;
        }
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: message.clone(),
        });
        noted.push(message);
    }
}

/// Elements the parser reports as not modelled (as upstream's parser does, so the chart model
/// stays identical to it) that the painter reads and draws anyway: picture options on a series
/// or a data point, which `chart_picture_fill` applies. Saying they are not drawn would be false.
fn drawn_anyway(message: &str) -> bool {
    let path = message.split(" is not modelled").next().unwrap_or("");
    matches!(path, "c:ser/c:pictureOptions" | "c:dPt/c:pictureOptions")
}

/// The local name in a parser message `c:parent/c:element is not modelled; ...`.
fn unmodelled_element(message: &str) -> Option<&str> {
    let path = message.split(" is not modelled").next()?;
    path.rsplit('/').next()?.strip_prefix("c:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::chart::{parse_chart_space_xml, ChartParseIssue};
    use nitro_xml_opc::opc::notices::take_notices;

    /// A line chart whose one series carries a trendline and error bars.
    const TRENDLINE_AND_ERROR_BARS: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:layout/><c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:trendline><c:trendlineType val="linear"/></c:trendline><c:errBars><c:errDir val="y"/><c:errBarType val="both"/><c:errValType val="fixedVal"/><c:noEndCap val="0"/><c:val val="1"/></c:errBars><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:lineChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;

    #[test]
    fn parser_not_modelled_message_names_trendline_and_error_bars() {
        // Catches: a parser message-format change that silently degrades the notice to raw text.
        let _ = take_notices();
        let issues = parse_chart_space_xml(TRENDLINE_AND_ERROR_BARS).issues;
        let names: Vec<&str> = issues
            .iter()
            .filter(|i| i.code == "CHART_ELEMENT_NOT_MODELLED")
            .map(|i| unmodelled_element(&i.message).expect("parser message names the element"))
            .collect();
        assert!(names.contains(&"trendline"), "{names:?}");
        assert!(names.contains(&"errBars"), "{names:?}");
        note_unmodelled_elements("ppt/charts/chart1.xml", &issues);
        let messages: Vec<String> = take_notices().into_iter().map(|n| n.message).collect();
        assert!(messages.contains(&"Chart ppt/charts/chart1.xml: trendline is not drawn.".into()));
        assert!(messages.contains(&"Chart ppt/charts/chart1.xml: errBars is not drawn.".into()));
    }

    #[test]
    fn shared_painter_notes_shown_labels_but_not_powerpoints_all_zero_group() {
        // Catches: labels the shared painter cannot draw being dropped without a notice, and the
        // all-zero `c:dLbls` PowerPoint writes on every chart raising one on every chart.
        let shown = TRENDLINE_AND_ERROR_BARS.replace(
            "<c:trendline>",
            "<c:dLbls><c:showVal val=\"1\"/></c:dLbls><c:trendline>",
        );
        let zero = TRENDLINE_AND_ERROR_BARS.replace(
            "<c:trendline>",
            "<c:dLbls><c:showVal val=\"0\"/><c:showCatName val=\"0\"/></c:dLbls><c:trendline>",
        );
        let _ = take_notices();
        note_undrawn_data_labels(
            "ppt/charts/chart1.xml",
            &parse_chart_space_xml(&zero).chart_space,
        );
        assert!(take_notices().is_empty());
        note_undrawn_data_labels(
            "ppt/charts/chart1.xml",
            &parse_chart_space_xml(&shown).chart_space,
        );
        let messages: Vec<String> = take_notices().into_iter().map(|n| n.message).collect();
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(
            messages[0].contains("data labels are not drawn"),
            "{messages:?}"
        );
    }

    #[test]
    fn unreadable_not_modelled_issue_keeps_its_own_message_once() {
        // Catches: an unmodelled issue whose message does not parse being dropped without a notice.
        let _ = take_notices();
        let issue = ChartParseIssue {
            code: "CHART_ELEMENT_NOT_MODELLED".into(),
            message: "something the parser could not name".into(),
        };
        note_unmodelled_elements("xl/charts/chart2.xml", &[issue.clone(), issue]);
        let messages: Vec<String> = take_notices().into_iter().map(|n| n.message).collect();
        assert_eq!(
            messages,
            vec!["Chart xl/charts/chart2.xml: something the parser could not name".to_string()]
        );
    }

    /// A bar series and one of its points with picture options, which the picture-fill painter draws.
    const PICTURE_OPTIONS: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:dPt><c:idx val="0"/><c:pictureOptions><c:pictureFormat val="stack"/></c:pictureOptions></c:dPt><c:pictureOptions><c:applyToFront val="1"/><c:pictureFormat val="stretch"/></c:pictureOptions><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;

    #[test]
    fn picture_options_are_parsed_and_raise_no_notice() {
        // Catches: a "pictureOptions is not drawn" notice for picture options the painter does draw, and a
        // parser change that stops reporting them (the chart model must match upstream's).
        let _ = take_notices();
        let parsed = parse_chart_space_xml(PICTURE_OPTIONS);
        let series = &parsed.chart_space.plot_area.groups[0].series[0];
        assert!(series.picture_options.is_some());
        assert!(series.data_points[0].picture_options.is_some());
        // The parser still reports both, as upstream's does; only the notice is held back.
        let reported: Vec<&str> = parsed.issues.iter().map(|i| i.message.as_str()).collect();
        assert!(
            reported
                .iter()
                .any(|m| m.starts_with("c:ser/c:pictureOptions ")),
            "{reported:?}"
        );
        assert!(
            reported
                .iter()
                .any(|m| m.starts_with("c:dPt/c:pictureOptions ")),
            "{reported:?}"
        );
        note_unmodelled_elements("ppt/charts/chart1.xml", &parsed.issues);
        let messages: Vec<String> = take_notices().into_iter().map(|n| n.message).collect();
        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn shared_painter_names_each_axis_option_it_ignores_and_nothing_else() {
        // Catches: axis options the shared painter ignores (as upstream's does) vanishing without
        // a notice, and a plain chart with gridlines on raising one anyway.
        let plain = PICTURE_OPTIONS.replace("<c:pictureOptions><c:applyToFront val=\"1\"/><c:pictureFormat val=\"stretch\"/></c:pictureOptions>", "")
            .replace("<c:dPt><c:idx val=\"0\"/><c:pictureOptions><c:pictureFormat val=\"stack\"/></c:pictureOptions></c:dPt>", "")
            .replace("<c:axPos val=\"l\"/>", "<c:axPos val=\"l\"/><c:majorGridlines/>");
        let space = parse_chart_space_xml(&plain).chart_space;
        assert_eq!(undrawn_axis_options_message(&space), None);
        let set = plain
            .replace(
                "<c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/>",
                "<c:orientation val=\"maxMin\"/><c:max val=\"9\"/><c:min val=\"1\"/></c:scaling><c:delete val=\"1\"/><c:axPos val=\"l\"/>",
            )
            .replace("<c:crossAx val=\"1\"/>", "<c:crossAx val=\"1\"/><c:crossesAt val=\"3\"/><c:majorUnit val=\"2\"/>");
        let message = undrawn_axis_options_message(&parse_chart_space_xml(&set).chart_space)
            .expect("options set");
        for what in [
            "axis minimum and maximum",
            "major unit",
            "deleted axis",
            "reversed axis order",
            "axis crossing",
        ] {
            assert!(message.contains(what), "{what}: {message}");
        }
        let no_grid = plain.replace("<c:majorGridlines/>", "");
        let message = undrawn_axis_options_message(&parse_chart_space_xml(&no_grid).chart_space)
            .expect("gridlines off");
        assert!(message.contains("major gridlines turned off"), "{message}");
    }
}
