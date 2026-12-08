// SPDX-License-Identifier: MIT
//! Tell the host which plot groups and axes the shared chart painter leaves out.

use nitro_xml_opc::chart::ChartSpace;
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
