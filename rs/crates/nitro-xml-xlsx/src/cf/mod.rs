// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/conditional.ts,
// layout/cf-evaluator.ts, cf-helpers.ts, cf-values.ts, ui/grid/icon-sets.ts;
// changes listed in PROVENANCE.md.
//! Conditional formatting read + evaluate + icon SVG (#150 soft / #18 leftover).

pub mod author;
pub mod edit;
mod eval;
mod expr;
mod icon_sets;
pub mod manage;
mod read;

pub use eval::{cf_at, cf_at_cached, cf_icon_at, CfApplied, CfIcon, CfPaintCache};
pub use icon_sets::{icon_body, icon_svg};
pub use read::{link_data_bar_extensions, read_conditional_formats};
