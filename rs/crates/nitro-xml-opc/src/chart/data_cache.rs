// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/chart/data-cache.ts; changes listed in PROVENANCE.md.

use super::model::{ChartDataCache, ChartDataSource};

/// The most points a series can have: the rows of a sheet. A larger count or index is a damaged file's.
pub(super) const MAX_POINTS: usize = 1_048_576;
/// The most empty points a count adds after the last one the file holds.
const MAX_BLANK_TAIL: usize = 65_536;

pub fn chart_cache_values(cache: Option<&ChartDataCache>) -> Vec<serde_json::Value> {
    let cache = match cache {
        Some(c) => c,
        None => return Vec::new(),
    };
    let numeric = cache.cache_type == "number";
    let mut out: Vec<Option<serde_json::Value>> = Vec::new();
    for point in &cache.points {
        let idx = match point.index {
            Some(i) => usize::try_from(i).unwrap_or(usize::MAX),
            None => out.len(),
        };
        if idx >= MAX_POINTS {
            continue;
        }
        let text = &point.value;
        let val = if numeric && !text.trim().is_empty() {
            let n = text.parse::<f64>();
            if let Ok(n) = n {
                if n.is_finite() {
                    serde_json::Value::from(n)
                } else {
                    serde_json::Value::String(text.clone())
                }
            } else {
                serde_json::Value::String(text.clone())
            }
        } else {
            serde_json::Value::String(text.clone())
        };
        if idx >= out.len() {
            out.resize(idx + 1, None);
        }
        out[idx] = Some(val);
    }
    let count = usize::try_from(cache.point_count.unwrap_or(0)).unwrap_or(0);
    let size = count.min(MAX_BLANK_TAIL).max(out.len());
    out.resize(size, None);
    out.into_iter()
        .map(|v| v.unwrap_or(serde_json::Value::String(String::new())))
        .collect()
}

pub fn chart_source_values(source: Option<&ChartDataSource>) -> Vec<serde_json::Value> {
    let cache = source
        .and_then(|s| s.cache.as_ref())
        .or_else(|| source.and_then(|s| s.levels.as_ref()?.first()));
    chart_cache_values(cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::parse_chart_space_xml;

    #[test]
    fn a_damaged_point_count_or_index_does_not_exhaust_memory() {
        // Catches: `<c:ptCount val="99999999999"/>`, or a point numbered -1 or in the billions, asking for terabytes and
        // taking the viewer down with the file (#882).
        for (count, index) in [("99999999999", "1"), ("2", "-1"), ("2", "99999999999")] {
            let xml = format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:ser><c:idx val="0"/><c:order val="0"/><c:val><c:numRef><c:f>S!$A$1:$A$2</c:f><c:numCache><c:ptCount val="{count}"/><c:pt idx="0"><c:v>7</c:v></c:pt><c:pt idx="{index}"><c:v>8</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
            );
            let space = parse_chart_space_xml(&xml).chart_space;
            let series = &space.plot_area.groups[0].series[0];
            let values = chart_source_values(series.values.as_ref());
            assert!(values.len() <= MAX_POINTS, "{count} {index}");
            assert_eq!(values[0], 7.0);
        }
    }
}
