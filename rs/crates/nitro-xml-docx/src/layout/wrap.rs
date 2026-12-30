// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/wrap.ts; changes listed in PROVENANCE.md.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::HashMap;

use super::paragraph_layout::LineBoxInsets;
use super::result::LayoutPageBox;

const SIDE_DISTANCE_PX: f64 = 12.0;
const MIN_SIDE_WIDTH_PX: f64 = 48.0;

#[derive(Clone, Debug)]
pub struct Exclusion {
    pub x_px: f64,
    pub y_px: f64,
    pub width_px: f64,
    pub height_px: f64,
    pub top_and_bottom: bool,
}

pub fn wrap_exclusions(pages: &[LayoutPageBox]) -> HashMap<usize, Vec<Exclusion>> {
    let mut exclusions = HashMap::new();
    for page in pages {
        let list = page
            .floats
            .as_ref()
            .map(|floats| {
                floats
                    .iter()
                    .filter(|float| float.wrap.as_deref().is_some_and(|w| w != "none"))
                    .map(|float| {
                        // A turned picture keeps its middle; the text goes around the room it covers.
                        let (width, height) = match &float.look {
                            Some(look) => look.bounds(float.width_px, float.height_px),
                            None => (float.width_px, float.height_px),
                        };
                        Exclusion {
                            x_px: float.x_px + (float.width_px - width) / 2.0 - SIDE_DISTANCE_PX,
                            y_px: float.y_px + (float.height_px - height) / 2.0,
                            width_px: width + SIDE_DISTANCE_PX * 2.0,
                            height_px: height,
                            top_and_bottom: float.wrap.as_deref() == Some("topAndBottom"),
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !list.is_empty() {
            exclusions.insert(page.index, list);
        }
    }
    exclusions
}

pub fn same_exclusions(
    a: &HashMap<usize, Vec<Exclusion>>,
    b: &HashMap<usize, Vec<Exclusion>>,
) -> bool {
    fn key(map: &HashMap<usize, Vec<Exclusion>>) -> String {
        let mut entries: Vec<_> = map.iter().collect();
        entries.small_sort_by_key(|(k, _)| *k);
        serde_json::to_string(
            &entries
                .iter()
                .map(|(page, list)| {
                    (
                        page,
                        list.iter()
                            .map(|item| {
                                (
                                    item.x_px.round() as i64,
                                    item.y_px.round() as i64,
                                    item.top_and_bottom,
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
        )
        .unwrap_or_default()
    }
    key(a) == key(b)
}

/// What `exclusions` leave of a line that starts `top` down the page in the column at `column_left_px`.
pub fn line_box(
    exclusions: &[Exclusion],
    top: f64,
    height_px: f64,
    column_left_px: f64,
    column_width_px: f64,
) -> LineBoxInsets {
    let mut left_inset_px = 0.0f64;
    let mut right_inset_px = 0.0f64;
    let mut gap_before_px = 0.0f64;
    for exclusion in exclusions {
        let overlaps_line =
            exclusion.y_px < top + height_px && exclusion.y_px + exclusion.height_px > top;
        let start = exclusion.x_px - column_left_px;
        let end = start + exclusion.width_px;
        if !overlaps_line || end <= 0.0 || start >= column_width_px {
            continue;
        }
        let left: f64 = start.max(0.0);
        let right: f64 = (column_width_px - end).max(0.0);
        if exclusion.top_and_bottom || left.max(right) < MIN_SIDE_WIDTH_PX {
            gap_before_px = gap_before_px.max(exclusion.y_px + exclusion.height_px - top);
            continue;
        }
        if left >= right {
            right_inset_px = right_inset_px.max(column_width_px - start);
        } else {
            left_inset_px = left_inset_px.max(end);
        }
    }
    LineBoxInsets {
        left_inset_px,
        right_inset_px,
        gap_before_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_goes_beside_a_picture_or_under_it() {
        // Catches: text drawn over a picture with square wrapping, a line squeezed into a gap too narrow to read, or text
        // beside a picture that asks for its lines alone.
        let picture = |x_px: f64, top_and_bottom: bool| Exclusion {
            x_px,
            y_px: 100.0,
            width_px: 200.0,
            height_px: 50.0,
            top_and_bottom,
        };
        let line = |e: Exclusion, top: f64| line_box(&[e], top, 20.0, 96.0, 600.0);
        let beside = line(picture(96.0, false), 110.0);
        assert_eq!((beside.left_inset_px, beside.right_inset_px), (200.0, 0.0));
        let beside = line(picture(496.0, false), 110.0);
        assert_eq!((beside.left_inset_px, beside.right_inset_px), (0.0, 200.0));
        for above_or_below in [70.0, 151.0] {
            let free = line(picture(96.0, false), above_or_below);
            assert_eq!((free.left_inset_px, free.gap_before_px), (0.0, 0.0));
        }
        assert_eq!(line(picture(96.0, true), 110.0).gap_before_px, 40.0);
        let mut wide = picture(96.0, false);
        wide.width_px = 590.0;
        assert_eq!(line(wide, 110.0).gap_before_px, 40.0);
    }
}
