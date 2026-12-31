// SPDX-License-Identifier: MIT
//! Excel (.xlsx / .xlsm / .xltx / .xltm) workbook model, built on [`nitro_xml_opc`].
//!
//! Stage 3 (#15): workbook part, shared strings, styles and theme. Stage 4 (#16): active worksheet
//! cell parse. Number formats and typed input live in [`numfmt`] (#17, #130); formatted cell
//! text in [`display_text`] (#130). Grid painters (#18) encode through [`nitro_xml_render`].

pub mod address;
pub mod autocomplete;
pub mod builtin_formats;
pub mod cells;
pub mod cf;
mod clock;
pub mod data_table;
pub mod dates;
pub mod display_text;
pub mod drawing;
pub mod edit;
pub mod editor;
pub mod engine_api;
pub mod error_check;
pub mod fast_hash;
pub mod find;
pub mod formula;
pub mod formula_text;
pub mod formula_translate;
pub mod go_to_special;
pub mod hyperlinks;
pub mod intern;
pub mod lazy;
pub mod metadata;
pub mod model;
pub mod names;
pub mod notes;
pub mod number_format;
pub mod numfmt;
pub mod page_layout;
pub mod password_hash;
pub mod pivot;
pub mod pivot_calc;
pub mod pivot_dates;
pub mod pivot_engine;
pub mod pivot_style;
pub mod pivot_view;
pub mod pivot_xml;
pub mod print;
pub mod read_api;
pub mod render;
pub mod row_blocks;
pub mod selection_stats;
pub mod shared_strings;
pub mod sheet_access;
pub mod sheet_data;
pub mod sheet_data_source;
pub mod sheet_props;
pub mod slicer;
pub mod sparklines;
pub mod style_parts;
pub mod styles;
pub mod tab_color;
pub mod table;
pub mod table_style;
pub mod theme;
pub mod threads;
pub mod trace;
pub mod validation;
pub mod view;
pub mod workbook;
pub mod worksheet;
pub mod write;
pub mod xml_util;

pub use address::{format_address, format_range, parse_address, parse_range};
pub use clock::{current_date_text, current_time_text, pin_clock, pin_harness_clock, ClockPin};
pub use display_text::{display_text, Cell};
pub use engine_api::{
    cell_range_json, cell_text_tsv, cell_text_tsv_in, cell_values_json, clipped_dims,
    column_display_texts, hyperlink_at, hyperlinks_in_sheet, search_sheets, search_workbook,
    visible_cell_text_tsv, visible_cell_text_tsv_dense, visible_sheets_json, SearchOptions,
};
pub use lazy::{open_first_view, open_first_view_arc, FirstView, ViewportRect};
pub use model::{stringify_json, WorkbookSlice};
pub use render::{paint_grid_frame, paint_grid_frame_host, GridPaintViewport};
pub use view::{dump_xlsx_view_ir, dump_xlsx_view_ir_string};
pub use workbook::{load_workbook, load_workbook_meta, parse_all_worksheets, parse_worksheet_at};
pub use write::{save_xlsx, save_xlsx_with_options, stale_cells, XlsxSaveOptions};
