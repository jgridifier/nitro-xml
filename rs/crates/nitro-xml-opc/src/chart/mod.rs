// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/chart/; changes listed in PROVENANCE.md.
//! Format-neutral chart model and `c:chartSpace` parser.

mod data_cache;
mod data_edit;
mod dom;
mod manual_layout;
mod model;
mod parse_chrome;
mod parse_plot;
mod parse_series;
mod parse_space;
mod parse_text;
mod parse_util;
mod restyle;
mod workbook;
mod xml_serialize;

pub use data_cache::{chart_cache_values, chart_source_values};
pub use data_edit::{
    chart_data, data_cells, set_chart_cells, set_chart_data, CellValue, ChartCells, ChartData,
    ChartDataSeries, DataCell,
};
pub use model::*;
pub use parse_space::{parse_chart_space_element, parse_chart_space_xml};
pub use restyle::{change_chart, describe_chart, ChartChange, CHART_TYPES};
pub use workbook::{add_data_sheet, patch_workbook, sheet_count};
