// SPDX-License-Identifier: MIT
//! Word (.docx) styles, numbering, theme and settings (Stage 4 port of ChristopherVR/ooxml@e66aaec).

#![allow(dead_code)] // Upstream-shaped layout API; not every helper is wired in the Rust viewer yet (#22).
#![allow(
    clippy::too_many_arguments,
    clippy::module_inception,
    clippy::large_enum_variant,
    clippy::manual_strip,
    clippy::manual_is_multiple_of,
    clippy::match_like_matches_macro,
    clippy::unnecessary_wraps,
    clippy::redundant_closure,
    clippy::single_char_pattern,
    clippy::if_same_then_else,
    clippy::unnecessary_lazy_evaluations,
    clippy::manual_unwrap_or,
    clippy::unnecessary_unwrap
)]

mod block_ids;
mod body;
mod body_blocks;
mod borders;
mod breaks;
mod chart_host;
mod chart_paint;
pub mod comment_model;
mod comments;
mod default_styles;
mod drawing;
pub mod dump;
pub mod edit;
pub mod edit_list;
pub mod editor;
mod equation;
mod field_runs;
mod fields;
mod hyperlink;
mod json_util;
mod layout;
mod ligatures;
pub mod merge3;
mod merge3_fnotes;
mod merge3_notes;
mod merge3_parts;
mod model_dump;
mod note_format;
mod notes;
mod numbering;
pub mod para_ids;
mod paragraph_alignment;
mod paragraph_scan;
pub mod picture_look;
pub mod proofing_lang;
mod resolve_table;
mod review_document_formatting;
mod review_formatting_display;
mod revisions;
mod run;
mod run_formatting;
mod run_properties;
mod sections;
mod settings;
mod simple_types;
mod styles;
mod tab_stops;
mod table;
pub mod table_style_gallery;
mod table_styles;
mod table_visuals;
mod theme;
mod theme_color;
pub mod view_refresh;
mod warnings;
mod watermark;
pub mod write;
mod xml_util;

pub use body::{
    get_media, parse_blocks_from_container, parse_blocks_from_container_limited, read_package,
    read_package_first_view, read_package_with_opts, story_id_prefix, BodyParseStats, BodyViewOpts,
    DocumentModel, LoadedDocument,
};
pub use write::{save_docx, save_docx_with_options, DocxSaveOptions};

/// Built-in `word/styles.xml` when the package has no styles part (upstream `DEFAULT_STYLES_XML`).
pub use default_styles::default_styles_xml;
pub use numbering::{
    compute_list_labels, display_list_label, format_list_number, parse_numbering_catalog,
    resolve_numbering_level, resolve_paragraph_numbering,
};
pub use settings::{
    parse_settings, read_page_setup, validate_page_setup, PageSetupValues, SectionProps,
};
pub use styles::{
    default_style_catalogs, paragraph_style_defined, parse_formatting, parse_outline_level,
    parse_paragraph_style_catalog, parse_quick_style_catalog, parse_run_style_catalog,
    quick_paragraph_styles, quick_style_catalog_from_package, resolve_paragraph_formatting,
    resolve_style_numbering, used_paragraph_style_ids, ParagraphProps, PAGINATION_KEYS,
};
pub use table_styles::parse_table_style_catalog;
pub use theme::{diagram_color_theme, parse_color_scheme_mapping, parse_theme};

pub mod render;
pub use editor::DocxEditor;
pub use layout::chrome::{has_title_page, story_of};
pub use layout::review_markup;
pub use layout::{
    apply_uax9_result, create_fake_measurer, layout_document, layout_document_model,
    layout_document_model_cached, layout_until_measured, measure_font_css, page_number_values,
    page_numbers, relayout_incremental, relayout_incremental_model, reorder_line_fragments_uax9,
    CachedLayout, CachedMeasurer, DirtyHint, LayoutResult, LayoutSession, MeasureCache, MeasureKey,
    MeasureSample, PendingKind, PendingMeasure, TickStatus,
};
pub use render::print::ActiveStory;
pub use render::{
    line_numbering_from_section, page_borders_from_section, paint_print_layout,
    paint_print_page_edits, paint_print_pages, paint_print_pages_spans, suppressed_line_number_ids,
    PageBorders, PageEdits, PagePaint, PageSpan, PageStack, PaintedPage, PrintLayoutOptions,
    PrintLineNumbering, PrintNow, PrintSession, Relayout, RelayoutStats,
    StringIntern as PrintStringIntern, FIRST_VIEW_BLOCK_CAP,
};
pub use review_formatting_display::{is_run_hidden_for_review, ReviewDisplayMode};
