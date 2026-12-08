// SPDX-License-Identifier: MIT
//! Tell the host which plot groups and axes the shared chart painter leaves out.

use nitro_xml_opc::chart::{ChartParseIssue, ChartSpace};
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

/// Record one notice per distinct element the parser left unmodelled (trendlines, error bars, ...)
/// in `part`, from the `CHART_ELEMENT_NOT_MODELLED` issues. Never changes the SVG.
pub fn note_unmodelled_elements(part: &str, issues: &[ChartParseIssue]) {
    let mut named: Vec<&str> = Vec::new();
    for issue in issues
        .iter()
        .filter(|i| i.code == "CHART_ELEMENT_NOT_MODELLED")
    {
        let Some(element) = unmodelled_element(&issue.message) else {
            continue;
        };
        if named.contains(&element) {
            continue;
        }
        named.push(element);
        note(Notice {
            code: "unsupported_content",
            part: part.to_string(),
            message: format!("Chart {part}: {element} is not drawn."),
        });
    }
}

/// The local name in a parser message `c:parent/c:element is not modelled; ...`.
fn unmodelled_element(message: &str) -> Option<&str> {
    let path = message.split(" is not modelled").next()?;
    path.rsplit('/').next()?.strip_prefix("c:")
}
