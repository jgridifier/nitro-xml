// SPDX-License-Identifier: MIT
//! Changes to the package outside the body's paragraphs and tables: page setup, headers and footers, styles,
//! theme, notes.
//!
//! The edit session keeps them as a log of small JSON ops (`DocxHost::package_ops`), part of every undo snapshot, and
//! the saver applies the log, in order, to the package it just wrote. An op therefore works on real parts and real
//! relationships, never has to know what else the session changed, and undo is dropping it from the log. The painted
//! view is built from the saved bytes, so it shows an op as soon as it is in the log.
//!
//! An op is `{"op": <kind>, ...}`; [`apply_all`] sends each to its kind's module.

mod design;
mod header_footer;
pub mod notes;
mod package;
pub(crate) mod section;
pub mod story;
mod styles;

pub(crate) use package::PackageEdit;

use serde_json::Value;

use crate::edit::host::DocxHost;

/// Apply `host`'s package ops to `saved` (the package written from the body model).
pub(crate) fn apply_all(host: &DocxHost, saved: Vec<u8>) -> Result<Vec<u8>, String> {
    if host.package_ops.is_empty() {
        return Ok(saved);
    }
    let mut package = PackageEdit::open(&saved)?;
    for op in &host.package_ops {
        apply(&mut package, host, op)?;
    }
    package.finish()
}

fn apply(package: &mut PackageEdit<'_>, host: &DocxHost, op: &Value) -> Result<(), String> {
    match op.get("op").and_then(Value::as_str).unwrap_or("") {
        "section" => section::apply(package, op),
        "sectionBreak" => header_footer::section_break(package, op),
        "headingList" => styles::heading_list(package, op),
        "tableStyle" => styles::table_style(package, op),
        "headerFooter" => header_footer::apply(package, op),
        "story" => story::apply(package, host, op),
        "clearStory" => header_footer::clear(package, op),
        "evenOdd" => {
            let on = op.get("on").and_then(Value::as_bool).unwrap_or(false);
            super::settings_part::even_odd_op(package, on)
        }
        "note" => notes::apply(package, op),
        "theme" => design::theme(package, op),
        "watermark" => design::watermark(package, op),
        "pageColor" => design::page_color(package, op),
        other => Err(format!("unknown package op {other:?}")),
    }
}

/// The `paraId`s package ops are anchored to: a paragraph an op writes into is not one the quick view refresh can
/// rebuild from the body model alone.
pub fn anchored_para_ids(ops: &[Value]) -> impl Iterator<Item = &str> {
    ops.iter()
        .filter_map(|op| op.get("at").and_then(Value::as_str))
}
