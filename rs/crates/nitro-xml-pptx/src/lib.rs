// SPDX-License-Identifier: MIT
//! PowerPoint (.pptx) presentation model, built on [`nitro_xml_opc`].
//!
//! Ports ChristopherVR/ooxml@e66aaec `src/core/pptx/core/` presentation load path (issue #24).
//! Ported modules carry Apache-2.0 headers; see `PROVENANCE.md`.

mod auto_number;
pub mod autocorrect;
mod east_asian_breaks;
pub mod edit;
pub mod editor;
mod inheritance;
mod ink;
mod inkml;
mod inline_equation;
mod level_style;
mod marker_style;
pub mod merge3;
mod merge3_deck;
mod merge3_out;
mod outer_shadow;
mod paragraph_trailing_space;
pub mod picture_adjust;
mod placeholder_defaults;
mod presentation;
mod slide;
pub mod slide_show;
mod table;
mod table_cell_text;
mod table_style;
mod table_style_builtins;
mod text;
mod text_body_rect;
mod text_layout;
mod theme;
mod unicode_script;
mod verified_text_rect_presets;
mod visual_3d_bevel;
mod visual_3d_camera_homography;
mod visual_3d_camera_homography_math;
mod visual_3d_camera_parametric;
mod visual_3d_materials;
pub mod write;

pub use presentation::{Error, Presentation, Slide};
pub use render::{
    dump_pptx_view_ir, dump_pptx_view_ir_string, paint_slide_frame, SlidePaintViewport,
};
pub use text_layout::TextAutoFitMode;
pub use write::{
    save_pptx, save_pptx_reporting, save_pptx_with_options, save_pptx_with_sources,
    PptxSaveOptions, SaveIds,
};

pub mod render;
