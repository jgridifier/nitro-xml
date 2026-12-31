// SPDX-License-Identifier: MIT
//! What Word's ribbon tabs run, one module per tab.
//!
//! A tab module lists its commands (`ITEMS`: the strip emits a button for each, and the shell ribbon hides a control
//! whose command the strip lacks), runs them (`*_command`, `None` for an id that is not the tab's) and reports what its
//! controls show for the caret (`*_state`, hidden `data-*` spans the shell reads after every chrome refresh, so they
//! have to be cheap: no layout, no whole-document walk).

mod design;
mod home;
mod insert;
mod layout;
mod picture;
mod references;
mod table;

pub(crate) use picture::Picked;

use crate::docx::DocxState;
use crate::office_edit::OfficeEffect;

/// A command id and the name the strip gives its button.
pub(crate) type Item = (&'static str, &'static str);

/// Every command the Word strip offers besides Save, Undo and Redo.
pub(crate) fn items() -> impl Iterator<Item = Item> {
    ENGINE_ITEMS
        .iter()
        .chain(home::ITEMS)
        .chain(insert::ITEMS)
        .chain(layout::ITEMS)
        .chain(table::ITEMS)
        .chain(picture::ITEMS)
        .chain(references::ITEMS)
        .chain(design::ITEMS)
        .chain(STORY_ITEMS)
        .copied()
}

impl DocxState {
    /// Run a tab's command. The part of `id` after `=`, when there is one, is the command's argument.
    pub(crate) fn ribbon_command(&mut self, id: &str) -> Option<Result<OfficeEffect, String>> {
        let (name, arg) = match id.split_once('=') {
            Some((name, arg)) => (name, Some(arg)),
            None => (id, None),
        };
        self.home_command(name, arg)
            .or_else(|| self.insert_command(name, arg))
            .or_else(|| self.layout_command(name, arg))
            .or_else(|| self.table_command(name, arg))
            .or_else(|| self.picture_command(name, arg))
            .or_else(|| self.references_command(name, arg))
            .or_else(|| self.design_command(name, arg))
            .or_else(|| self.header_footer_command(name, arg.unwrap_or("")))
    }

    /// The hidden state spans of every tab.
    pub(crate) fn ribbon_state(&self) -> String {
        let text = self.story_ref().unwrap_or(self);
        [
            text.home_state(),
            text.link_state(),
            self.insert_state(),
            self.layout_state(),
            text.table_state(),
            text.picture_state(),
            self.references_state(),
            self.design_state(),
            self.story_state(),
        ]
        .concat()
    }

    /// Append one op to the package log (`nitro_xml_docx::write::package_ops`) as an undo step named `label`.
    pub(crate) fn push_package_op(
        &mut self,
        label: &str,
        op: serde_json::Value,
    ) -> Result<OfficeEffect, String> {
        self.push_package_ops(label, vec![op])
    }

    /// Append several ops as one undo step.
    pub(crate) fn push_package_ops(
        &mut self,
        label: &str,
        ops: Vec<serde_json::Value>,
    ) -> Result<OfficeEffect, String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.session
            .batch(label, |host: &mut nitro_xml_docx::edit::DocxHost| {
                host.ensure_base_blocks();
                host.package_ops.extend(ops.iter().cloned());
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        Ok(OfficeEffect::Applied)
    }
}

/// The Header & Footer tab (`docx_story`).
const STORY_ITEMS: &[Item] = &[
    ("headerfooter.edit", "Edit Header and Footer"),
    ("headerfooter.first", "Different First Page"),
    ("headerfooter.odd-even", "Different Odd & Even Pages"),
    ("headerfooter.header-distance", "Header from Top"),
    ("headerfooter.footer-distance", "Footer from Bottom"),
    ("headerfooter.remove", "Remove Header or Footer"),
];

/// Commands the editor core runs (`nitro_xml_docx::editor::commands`), not a tab module.
const ENGINE_ITEMS: &[Item] = &[
    ("home.cut", "Cut"),
    ("home.copy", "Copy"),
    ("home.paste", "Paste"),
    ("home.paste-text", "Keep Text Only"),
    ("home.bold", "Bold"),
    ("home.italic", "Italic"),
    ("home.underline", "Underline"),
    ("home.double-underline", "Double Underline"),
    ("home.caps", "All Caps"),
    ("home.small-caps", "Small Caps"),
    ("home.double-strike", "Double Strikethrough"),
    ("home.hidden", "Hidden"),
    ("home.expand-spacing", "Expand"),
    ("home.condense-spacing", "Condense"),
    ("home.scale-up", "Scale Up"),
    ("home.scale-down", "Scale Down"),
    ("home.strikethrough", "Strikethrough"),
    ("home.highlight", "Highlight"),
    ("home.subscript", "Subscript"),
    ("home.superscript", "Superscript"),
    ("home.font-name", "Font"),
    ("home.indent", "Increase Indent"),
    ("home.outdent", "Decrease Indent"),
    ("home.indent-right", "Increase Right Indent"),
    ("home.outdent-right", "Decrease Right Indent"),
    ("home.line-spacing", "Line Spacing"),
    ("home.shading", "Shade"),
    ("home.border-bottom", "Bottom Border"),
    ("home.border-top", "Top Border"),
    ("home.border-left", "Left Border"),
    ("home.border-right", "Right Border"),
    ("home.border-double", "Double Border"),
    ("home.border-dash", "Dashed Border"),
    ("home.border-dot", "Dotted Border"),
    ("home.landscape", "Landscape"),
    ("home.narrow-margins", "Narrow Margins"),
    ("home.moderate-margins", "Moderate Margins"),
    ("home.wide-margins", "Wide Margins"),
    ("home.page-a4", "A4"),
    ("home.page-legal", "Legal"),
    ("review.view-all", "All Markup"),
    ("review.view-simple", "Simple Markup"),
    ("review.view-final", "No Markup"),
    ("review.view-original", "Original"),
    ("review.accept", "Accept"),
    ("review.reject", "Reject"),
    ("review.prev", "Previous Change"),
    ("review.next", "Next Change"),
    ("review.accept-all", "Accept All"),
    ("review.reject-all", "Reject All"),
    ("home.page-break-before", "Page Break Before"),
    ("home.space-before", "Space Before"),
    ("home.space-after", "Space After"),
    ("home.hanging-indent", "Hanging"),
    ("home.first-line", "First Line"),
    ("home.bullets", "Bullets"),
    ("home.align-left", "Align Left"),
    ("home.align-center", "Center"),
    ("home.align-right", "Align Right"),
    ("home.align-justify", "Justify"),
    ("home.numbering", "Numbering"),
    ("home.multilevel", "Multilevel List"),
    ("home.marks", "Show/Hide \u{b6}"),
    ("home.select-all", "Select All"),
    ("home.style-normal", "Normal"),
    ("home.style-title", "Title"),
    ("home.style-heading-1", "Heading 1"),
    ("home.style-heading-2", "Heading 2"),
    ("home.style-heading-3", "Heading 3"),
    ("home.font-size", "Font Size"),
    ("home.grow-font", "Grow Font"),
    ("home.shrink-font", "Shrink Font"),
    ("home.font-color", "Font Color"),
    ("table.insert-row", "Insert Row"),
    ("table.delete-row", "Delete Row"),
    ("table.insert-column", "Insert Column"),
    ("table.delete-column", "Delete Column"),
    ("table.cell-text", "Cell Text"),
    ("insert.table", "Table"),
    ("insert.picture", "Picture"),
    ("insert.equation", "Equation"),
    ("insert.page-break", "Page Break"),
    ("table.delete", "Delete Table"),
    ("tablelayout.row-above", "Insert Above"),
    ("tablelayout.row-below", "Insert Below"),
    ("tablelayout.col-left", "Insert Left"),
    ("tablelayout.col-right", "Insert Right"),
    ("tablelayout.delete-row", "Delete Rows"),
    ("tablelayout.delete-column", "Delete Columns"),
    ("tablelayout.delete-table", "Delete Table"),
];
