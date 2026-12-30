// SPDX-License-Identifier: MIT
//! WASM-facing command registry facade for editor chrome (#53).
//!
//! Runners stay stubs until #66+; ribbon and shortcuts share ids with upstream.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};

use nitro_xml::opc::edit::{Command, CommandRegistry, EditError};
use serde_json::Value;

/// Chrome-layer metadata (upstream `Command` fields not stored on opc `Command`).
#[derive(Debug, Clone)]
pub struct CommandMeta {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub editing: bool,
}

macro_rules! chrome_cmd {
    ($id:expr, $label:expr, $shortcut:expr, $editing:expr) => {
        CommandMeta {
            id: $id,
            label: $label,
            shortcut: $shortcut,
            editing: $editing,
        }
    };
}

/// Every Home ribbon control + shortcut command id with display metadata.
pub const CHROME_COMMANDS: &[CommandMeta] = &[
    chrome_cmd!("home.paste", "Paste", Some("Ctrl+V"), true),
    chrome_cmd!("home.paste-values", "Paste Values", None, true),
    chrome_cmd!("home.paste-formulas", "Paste Formulas", None, true),
    chrome_cmd!("home.paste-formatting", "Paste Formatting", None, true),
    chrome_cmd!("home.paste-transpose", "Transpose", None, true),
    chrome_cmd!(
        "home.paste-values-number",
        "Paste Values and Number Formatting",
        None,
        true
    ),
    chrome_cmd!(
        "home.paste-values-source",
        "Paste Values and Source Formatting",
        None,
        true
    ),
    chrome_cmd!(
        "home.paste-formulas-number",
        "Paste Formulas and Number Formatting",
        None,
        true
    ),
    chrome_cmd!("home.paste-no-borders", "Paste with No Borders", None, true),
    chrome_cmd!(
        "home.paste-column-widths",
        "Paste and Keep Source Column Widths",
        None,
        true
    ),
    chrome_cmd!("home.paste-link", "Paste Link", None, true),
    chrome_cmd!(
        "home.paste-special",
        "Paste Special...",
        Some("Ctrl+Alt+V"),
        true
    ),
    chrome_cmd!("home.cut", "Cut", Some("Ctrl+X"), true),
    chrome_cmd!("home.copy", "Copy", Some("Ctrl+C"), false),
    chrome_cmd!("home.format-painter", "Format Painter", None, true),
    chrome_cmd!(
        "home.format-copy",
        "Copy Formatting",
        Some("Ctrl+Shift+C"),
        true
    ),
    chrome_cmd!(
        "home.format-paste",
        "Paste Formatting",
        Some("Ctrl+Shift+V"),
        true
    ),
    chrome_cmd!("home.font-name", "Font", None, true),
    chrome_cmd!("home.font-size", "Font Size", None, true),
    chrome_cmd!(
        "home.grow-font",
        "Increase Font Size",
        Some("Ctrl+Shift+>"),
        true
    ),
    chrome_cmd!(
        "home.shrink-font",
        "Decrease Font Size",
        Some("Ctrl+Shift+<"),
        true
    ),
    chrome_cmd!("home.bold", "Bold", Some("Ctrl+B"), true),
    chrome_cmd!("home.italic", "Italic", Some("Ctrl+I"), true),
    chrome_cmd!("home.underline", "Underline", Some("Ctrl+U"), true),
    chrome_cmd!("home.underline-double", "Double Underline", None, true),
    chrome_cmd!("home.strikethrough", "Strikethrough", Some("Ctrl+5"), true),
    chrome_cmd!("home.borders", "Borders", None, true),
    chrome_cmd!("home.border-bottom", "Bottom Border", None, true),
    chrome_cmd!("home.border-top", "Top Border", None, true),
    chrome_cmd!("home.border-left", "Left Border", None, true),
    chrome_cmd!("home.border-right", "Right Border", None, true),
    chrome_cmd!("home.border-none", "No Border", None, true),
    chrome_cmd!("home.border-all", "All Borders", None, true),
    chrome_cmd!("home.border-outside", "Outside Borders", None, true),
    chrome_cmd!("home.border-thick-box", "Thick Box Border", None, true),
    chrome_cmd!(
        "home.border-thick-outside",
        "Thick Outside Borders",
        None,
        true
    ),
    chrome_cmd!(
        "home.border-bottom-double",
        "Bottom Double Border",
        None,
        true
    ),
    chrome_cmd!(
        "home.border-thick-bottom",
        "Thick Bottom Border",
        None,
        true
    ),
    chrome_cmd!(
        "home.border-top-bottom",
        "Top and Bottom Border",
        None,
        true
    ),
    chrome_cmd!("home.borders-more", "More Borders...", None, true),
    chrome_cmd!("home.fill-color", "Fill Color", None, true),
    chrome_cmd!("home.font-color", "Font Color", None, true),
    chrome_cmd!("home.font-settings", "Font Settings", None, true),
    chrome_cmd!("home.align-top", "Top Align", None, true),
    chrome_cmd!("home.align-middle", "Middle Align", None, true),
    chrome_cmd!("home.align-bottom", "Bottom Align", None, true),
    chrome_cmd!("home.orientation", "Orientation", None, true),
    chrome_cmd!(
        "home.alignment-settings",
        "Format Cell Alignment",
        None,
        true
    ),
    chrome_cmd!("home.wrap-text", "Wrap Text", None, true),
    chrome_cmd!("home.align-left", "Align Left", None, true),
    chrome_cmd!("home.align-center", "Center", None, true),
    chrome_cmd!("home.align-right", "Align Right", None, true),
    chrome_cmd!("home.indent-decrease", "Decrease Indent", None, true),
    chrome_cmd!("home.indent-increase", "Increase Indent", None, true),
    chrome_cmd!("home.merge-center", "Merge & Center", None, true),
    chrome_cmd!("home.merge-across", "Merge Across", None, true),
    chrome_cmd!("home.merge-cells", "Merge Cells", None, true),
    chrome_cmd!("home.unmerge", "Unmerge Cells", None, true),
    chrome_cmd!("home.number-format", "Number Format", None, true),
    chrome_cmd!("home.number-settings", "Number Format Settings", None, true),
    chrome_cmd!("home.accounting", "Accounting Number Format", None, true),
    chrome_cmd!(
        "home.accounting-more",
        "More Accounting Formats...",
        None,
        true
    ),
    chrome_cmd!("home.percent", "Percent Style", None, true),
    chrome_cmd!("home.comma", "Comma Style", None, true),
    chrome_cmd!("home.decimal-increase", "Increase Decimal", None, true),
    chrome_cmd!("home.decimal-decrease", "Decrease Decimal", None, true),
    chrome_cmd!("home.cf-quick", "Conditional Formatting", None, true),
    chrome_cmd!("home.cf-data-bar", "Data Bars", None, true),
    chrome_cmd!("home.cf-color-scale", "Color Scales", None, true),
    chrome_cmd!("home.cf-icon-set", "Icon Sets", None, true),
    chrome_cmd!("home.cf-new-rule", "New Rule...", None, true),
    chrome_cmd!(
        "home.cf-clear-selection",
        "Clear Rules from Selected Cells",
        None,
        true
    ),
    chrome_cmd!(
        "home.cf-clear-sheet",
        "Clear Rules from Entire Sheet",
        None,
        true
    ),
    chrome_cmd!("home.cf-manage", "Manage Rules...", None, true),
    chrome_cmd!("home.format-as-table", "Format as Table", None, true),
    chrome_cmd!("home.cell-styles", "Cell Styles", None, true),
    chrome_cmd!("cells.insert-split", "Insert", None, true),
    chrome_cmd!("cells.delete-split", "Delete", None, true),
    chrome_cmd!(
        "cells.insert",
        "Insert Cells...",
        Some("Ctrl+Shift++"),
        true
    ),
    chrome_cmd!("cells.delete", "Delete Cells...", Some("Ctrl+-"), true),
    chrome_cmd!("cells.insert-rows", "Insert Sheet Rows", None, true),
    chrome_cmd!("cells.delete-rows", "Delete Sheet Rows", None, true),
    chrome_cmd!("cells.insert-columns", "Insert Sheet Columns", None, true),
    chrome_cmd!("cells.delete-columns", "Delete Sheet Columns", None, true),
    chrome_cmd!("sheet.insert", "Insert Sheet", None, true),
    chrome_cmd!("sheet.delete", "Delete Sheet", None, true),
    chrome_cmd!("format.row-height", "Row Height...", None, true),
    chrome_cmd!("format.autofit-rows", "AutoFit Row Height", None, true),
    chrome_cmd!("format.column-width", "Column Width...", None, true),
    chrome_cmd!("format.autofit-columns", "AutoFit Column Width", None, true),
    chrome_cmd!("format.default-width", "Default Width...", None, true),
    chrome_cmd!("format.hide-rows", "Hide Rows", None, true),
    chrome_cmd!("format.hide-columns", "Hide Columns", None, true),
    chrome_cmd!("sheet.hide", "Hide Sheet", None, true),
    chrome_cmd!("format.unhide-rows", "Unhide Rows", None, true),
    chrome_cmd!("format.unhide-columns", "Unhide Columns", None, true),
    chrome_cmd!("sheet.unhide", "Unhide Sheet...", None, true),
    chrome_cmd!("sheet.rename", "Rename Sheet", None, true),
    chrome_cmd!("sheet.move-copy", "Move or Copy Sheet...", None, true),
    chrome_cmd!("sheet.tab-color", "Tab Color", None, true),
    chrome_cmd!("review.protect-sheet", "Protect Sheet", None, true),
    chrome_cmd!("format.lock-cell", "Lock Cell", None, true),
    chrome_cmd!("format.cells", "Format Cells...", Some("Ctrl+1"), true),
    chrome_cmd!("home.autosum", "AutoSum", Some("Alt+="), true),
    chrome_cmd!("home.autosum-average", "Average", None, true),
    chrome_cmd!("home.autosum-count", "Count Numbers", None, true),
    chrome_cmd!("home.autosum-max", "Max", None, true),
    chrome_cmd!("home.autosum-min", "Min", None, true),
    chrome_cmd!("home.autosum-more", "More Functions...", None, true),
    chrome_cmd!("home.fill-down", "Down", Some("Ctrl+D"), true),
    chrome_cmd!("home.fill-right", "Right", Some("Ctrl+R"), true),
    chrome_cmd!("home.fill-up", "Up", None, true),
    chrome_cmd!("home.fill-left", "Left", None, true),
    chrome_cmd!("home.fill-series", "Series...", None, true),
    chrome_cmd!("home.clear-all", "Clear All", None, true),
    chrome_cmd!("home.clear-formats", "Clear Formats", None, true),
    chrome_cmd!("home.clear-contents", "Clear Contents", None, true),
    chrome_cmd!(
        "home.clear-comments",
        "Clear Comments and Notes",
        None,
        true
    ),
    chrome_cmd!("home.clear-hyperlinks", "Clear Hyperlinks", None, true),
    chrome_cmd!("data.sort-asc", "Sort A to Z", None, true),
    chrome_cmd!("data.sort-desc", "Sort Z to A", None, true),
    chrome_cmd!("data.sort-custom", "Custom Sort...", None, true),
    chrome_cmd!("data.filter", "Filter", Some("Ctrl+Shift+L"), true),
    chrome_cmd!(
        "data.filter-cell-value",
        "Filter by Selected Cell's Value",
        None,
        true
    ),
    chrome_cmd!("data.filter-clear", "Clear", None, true),
    chrome_cmd!("data.filter-reapply", "Reapply", None, true),
    chrome_cmd!("data.validation", "Data Validation...", None, true),
    chrome_cmd!("data.text-to-columns", "Text to Columns...", None, true),
    chrome_cmd!("data.remove-duplicates", "Remove Duplicates...", None, true),
    chrome_cmd!("data.flash-fill", "Flash Fill", Some("Ctrl+E"), true),
    chrome_cmd!("data.subtotal", "Subtotal...", None, true),
    chrome_cmd!("data.goal-seek", "Goal Seek...", None, true),
    chrome_cmd!("data.data-table", "Data Table...", None, true),
    chrome_cmd!("data.group", "Group...", Some("Alt+Shift+Right"), true),
    chrome_cmd!("data.ungroup", "Ungroup...", Some("Alt+Shift+Left"), true),
    chrome_cmd!("data.clear-outline", "Clear Outline", None, true),
    chrome_cmd!("data.show-detail", "Show Detail", None, true),
    chrome_cmd!("data.hide-detail", "Hide Detail", None, true),
    chrome_cmd!("home.find", "Find...", Some("Ctrl+F"), false),
    chrome_cmd!("home.replace", "Replace...", Some("Ctrl+H"), true),
    chrome_cmd!("home.go-to", "Go To...", Some("Ctrl+G"), false),
    chrome_cmd!("home.go-to-special", "Go To Special...", None, false),
    chrome_cmd!("home.select-formulas", "Formulas", None, false),
    chrome_cmd!("home.select-comments", "Notes", None, false),
    chrome_cmd!(
        "home.select-conditional",
        "Conditional Formatting",
        None,
        false
    ),
    chrome_cmd!("home.select-constants", "Constants", None, false),
    chrome_cmd!("home.select-validation", "Data Validation", None, false),
    // Shortcut-only / file / edit ids
    chrome_cmd!("file.save", "Save", Some("Ctrl+S"), true),
    chrome_cmd!("file.open", "Open", Some("Ctrl+O"), true),
    chrome_cmd!("file.new", "New workbook", Some("Ctrl+N"), true),
    chrome_cmd!("file.print", "Print", Some("Ctrl+P"), false),
    chrome_cmd!("file.export-pdf", "Save as PDF", None, false),
    chrome_cmd!("edit.undo", "Undo", Some("Ctrl+Z"), true),
    chrome_cmd!("edit.redo", "Redo", Some("Ctrl+Y"), true),
    chrome_cmd!("home.format-general", "General number format", None, true),
    chrome_cmd!("home.format-currency", "Currency format", None, true),
    chrome_cmd!("home.format-percent", "Percentage format", None, true),
    chrome_cmd!("home.format-scientific", "Scientific format", None, true),
    chrome_cmd!("home.format-date", "Date format", None, true),
    chrome_cmd!("home.format-time", "Time format", None, true),
    chrome_cmd!("home.format-number", "Number format", None, true),
    chrome_cmd!("home.format-long-date", "Long Date format", None, true),
    chrome_cmd!("home.format-fraction", "Fraction format", None, true),
    chrome_cmd!("home.format-text", "Text format", None, true),
    chrome_cmd!(
        "format.cells-font",
        "Format Cells, Font tab",
        Some("Ctrl+Shift+F"),
        true
    ),
    chrome_cmd!("edit.insert-date", "Insert the current date", None, true),
    chrome_cmd!("edit.insert-time", "Insert the current time", None, true),
    chrome_cmd!("formulas.show-formulas", "Show Formulas", None, true),
    chrome_cmd!("edit.select-column", "Select the entire column", None, true),
    chrome_cmd!("edit.select-row", "Select the entire row", None, true),
    chrome_cmd!(
        "sheet.previous",
        "Previous sheet",
        Some("Ctrl+PageUp"),
        false
    ),
    chrome_cmd!("sheet.next", "Next sheet", Some("Ctrl+PageDown"), false),
    chrome_cmd!("insert.table", "Create a table", None, true),
    chrome_cmd!("table.convert-to-range", "Convert to Range", None, true),
    chrome_cmd!("insert.pivot-table", "PivotTable...", None, true),
    chrome_cmd!("data.refresh-all", "Refresh All", None, true),
    chrome_cmd!("pivot.refresh", "Refresh", None, true),
    chrome_cmd!("pivot.change-source", "Change Data Source...", None, true),
    chrome_cmd!("pivot.field-list", "Field List", None, true),
    chrome_cmd!("pivot.expand", "Expand Field", None, true),
    chrome_cmd!("pivot.collapse", "Collapse Field", None, true),
    chrome_cmd!("pivot.group", "Group Field...", None, true),
    chrome_cmd!("pivot.ungroup", "Ungroup", None, true),
    chrome_cmd!("pivot.calculated-field", "Calculated Field...", None, true),
    chrome_cmd!("pivot.clear", "Clear PivotTable", None, true),
    chrome_cmd!("pivot.remove", "Delete PivotTable", None, true),
    chrome_cmd!("pivot.layout", "Report Layout", None, true),
    chrome_cmd!("pivot.subtotals", "Subtotals", None, true),
    chrome_cmd!("pivot.grand-totals", "Grand Totals", None, true),
    chrome_cmd!("pivot.style", "PivotTable Style", None, true),
    chrome_cmd!("pivot.row-headers", "Row Headers", None, true),
    chrome_cmd!("pivot.column-headers", "Column Headers", None, true),
    chrome_cmd!("pivot.banded-rows", "Banded Rows", None, true),
    chrome_cmd!("pivot.banded-columns", "Banded Columns", None, true),
    chrome_cmd!("insert.slicer", "Slicer...", None, true),
    chrome_cmd!("slicer.settings", "Slicer Settings...", None, true),
    chrome_cmd!("slicer.header", "Slicer Header", None, true),
    chrome_cmd!("slicer.columns", "Slicer Columns", None, true),
    chrome_cmd!("slicer.style", "Slicer Style", None, true),
    chrome_cmd!("slicer.sort", "Sort Slicer Buttons", None, true),
    chrome_cmd!("slicer.clear", "Clear Slicer Filter", None, true),
    chrome_cmd!("slicer.multi", "Slicer Multi-Select", None, true),
    chrome_cmd!("slicer.delete", "Delete Slicer", None, true),
    chrome_cmd!("insert.sparkline-line", "Line Sparklines...", None, true),
    chrome_cmd!(
        "insert.sparkline-column",
        "Column Sparklines...",
        None,
        true
    ),
    chrome_cmd!(
        "insert.sparkline-winloss",
        "Win/Loss Sparklines...",
        None,
        true
    ),
    chrome_cmd!("sparkline.edit-data", "Edit Data...", None, true),
    chrome_cmd!("sparkline.kind", "Sparkline Type", None, true),
    chrome_cmd!("sparkline.high", "High Point", None, true),
    chrome_cmd!("sparkline.low", "Low Point", None, true),
    chrome_cmd!("sparkline.negative", "Negative Points", None, true),
    chrome_cmd!("sparkline.first", "First Point", None, true),
    chrome_cmd!("sparkline.last", "Last Point", None, true),
    chrome_cmd!("sparkline.markers", "Markers", None, true),
    chrome_cmd!("sparkline.axis", "Show Axis", None, true),
    chrome_cmd!("sparkline.same-scale", "Same Scale for All", None, true),
    chrome_cmd!("sparkline.color", "Sparkline Color", None, true),
    chrome_cmd!("sparkline.clear", "Clear Selected Sparklines", None, true),
    chrome_cmd!("sparkline.clear-group", "Clear Sparkline Group", None, true),
    chrome_cmd!("table.name", "Table Name", None, true),
    chrome_cmd!("table.resize", "Resize Table", None, true),
    chrome_cmd!("table.header-row", "Header Row", None, true),
    chrome_cmd!("table.total-row", "Total Row", None, true),
    chrome_cmd!("table.filter-button", "Filter Button", None, true),
    chrome_cmd!("table.banded-rows", "Banded Rows", None, true),
    chrome_cmd!("table.banded-columns", "Banded Columns", None, true),
    chrome_cmd!("table.first-column", "First Column", None, true),
    chrome_cmd!("table.last-column", "Last Column", None, true),
    chrome_cmd!("insert.link", "Insert link", Some("Ctrl+K"), true),
    chrome_cmd!("insert.chart-column", "Column Chart", Some("Alt+F1"), true),
    chrome_cmd!("insert.chart-bar", "Bar Chart", None, true),
    chrome_cmd!("insert.chart-line", "Line Chart", None, true),
    chrome_cmd!("insert.chart-pie", "Pie Chart", None, true),
    chrome_cmd!("chart.delete", "Delete Chart", None, true),
    chrome_cmd!("chart.nudge-left", "Nudge Chart Left", None, true),
    chrome_cmd!("chart.nudge-right", "Nudge Chart Right", None, true),
    chrome_cmd!("chart.nudge-up", "Nudge Chart Up", None, true),
    chrome_cmd!("chart.nudge-down", "Nudge Chart Down", None, true),
    chrome_cmd!("chart.type-column", "Change to Column Chart", None, true),
    chrome_cmd!("chart.type-bar", "Change to Bar Chart", None, true),
    chrome_cmd!("chart.type-line", "Change to Line Chart", None, true),
    chrome_cmd!("chart.type-pie", "Change to Pie Chart", None, true),
    chrome_cmd!("insert.chart", "Insert Chart", None, true),
    chrome_cmd!("chart.type", "Change Chart Type", None, true),
    chrome_cmd!("chart.legend", "Chart Legend", None, true),
    chrome_cmd!("chart.labels", "Chart Data Labels", None, true),
    chrome_cmd!("chart.gridlines", "Chart Gridlines", None, true),
    chrome_cmd!("chart.titles", "Chart Titles", None, true),
    chrome_cmd!("chart.range", "Select Chart Data", None, true),
    chrome_cmd!("chart.switch", "Switch Row/Column", None, true),
    chrome_cmd!("review.new-comment", "New comment", None, true),
    chrome_cmd!("review.new-note", "New Note", Some("Shift+F2"), true),
    chrome_cmd!("review.edit-note", "Edit Note", None, true),
    chrome_cmd!("review.delete-note", "Delete Note", None, true),
    chrome_cmd!("review.toggle-note", "Show/Hide Note", None, true),
    chrome_cmd!("review.show-all-notes", "Show All Notes", None, true),
    chrome_cmd!("formulas.calculate-now", "Calculate Now", None, true),
    chrome_cmd!("edit.repeat", "Repeat", Some("F4"), true),
    chrome_cmd!(
        "formulas.insert-function",
        "Insert Function...",
        Some("Shift+F3"),
        true
    ),
    chrome_cmd!(
        "formulas.name-manager",
        "Name Manager...",
        Some("Ctrl+F3"),
        true
    ),
    chrome_cmd!("formulas.define-name", "Define Name...", None, true),
    chrome_cmd!(
        "formulas.error-menu",
        "Error Checking Menu",
        Some("Alt+Shift+F10"),
        true
    ),
    chrome_cmd!("formulas.trace-precedents", "Trace Precedents", None, false),
    chrome_cmd!("formulas.trace-dependents", "Trace Dependents", None, false),
    chrome_cmd!("formulas.remove-arrows", "Remove Arrows", None, false),
    chrome_cmd!(
        "formulas.go-to-precedents",
        "Go To Precedents",
        Some("Ctrl+["),
        false
    ),
    chrome_cmd!(
        "formulas.go-to-dependents",
        "Go To Dependents",
        Some("Ctrl+]"),
        false
    ),
    chrome_cmd!("formulas.evaluate", "Evaluate Formula...", None, false),
];

/// Chrome command facade: opc registry + ribbon-action tracking + metadata map.
pub struct ChromeCommands {
    registry: CommandRegistry,
    meta: BTreeMap<String, CommandMeta>,
    read_only: bool,
    /// Toggle commands that read as pressed for the current selection.
    checked: BTreeSet<String>,
    pub last_ribbon_action: Option<String>,
}

impl Default for ChromeCommands {
    fn default() -> Self {
        Self::new()
    }
}

impl ChromeCommands {
    pub fn new() -> Self {
        Self {
            registry: CommandRegistry::new(),
            meta: BTreeMap::new(),
            read_only: true,
            // Excel's default vertical alignment is bottom, so a fresh chrome presses Bottom Align.
            checked: BTreeSet::from(["home.align-bottom".to_string()]),
            last_ribbon_action: None,
        }
    }

    pub fn register_chrome_stubs(&mut self) {
        for m in CHROME_COMMANDS {
            let mut cmd = Command::stub(m.id, m.label);
            cmd.editing = m.editing;
            self.registry.register(cmd);
            self.meta.insert(m.id.to_string(), m.clone());
        }
        for sc in super::shortcuts::SHORTCUTS {
            if let Some(id) = sc.command {
                if self.meta.contains_key(id) {
                    continue;
                }
                let cmd = Command::stub(id, sc.label);
                self.registry.register(cmd);
                self.meta.insert(
                    id.to_string(),
                    CommandMeta {
                        id,
                        label: sc.label,
                        shortcut: sc.keys.first().copied(),
                        editing: true,
                    },
                );
            }
        }
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
        self.registry.set_read_only(read_only);
    }

    pub fn label(&self, id: &str) -> Option<&str> {
        self.meta.get(id).map(|m| m.label)
    }

    pub fn shortcut_display(&self, id: &str) -> Option<String> {
        self.meta
            .get(id)
            .and_then(|m| m.shortcut)
            .map(|s| s.to_string())
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.registry.is_enabled(id)
    }

    pub fn is_checked(&self, id: &str) -> bool {
        self.checked.contains(id)
    }

    /// Replace the pressed set with the toggles the current selection has on.
    /// Returns whether it changed, so the caller only rebuilds the strip when needed.
    pub fn set_checked<I: IntoIterator<Item = String>>(&mut self, ids: I) -> bool {
        let next: BTreeSet<String> = ids.into_iter().collect();
        if next == self.checked {
            return false;
        }
        self.checked = next;
        true
    }

    pub fn dispatch(&mut self, id: &str, host: &mut dyn Any) -> Result<(), EditError> {
        if !self.registry.is_enabled(id) {
            return Err(EditError::unsupported(id));
        }
        self.last_ribbon_action = Some(id.to_string());
        let _ = self.registry.run(id, host, &Value::Null)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_command_disabled_when_readonly() {
        // Catches: editing ribbon commands must not run in read-only mode.
        let mut chrome = ChromeCommands::new();
        chrome.register_chrome_stubs();
        chrome.set_read_only(true);
        assert!(!chrome.is_enabled("home.bold"));
        let host: &mut dyn Any = &mut ();
        assert!(chrome.dispatch("home.bold", host).is_err());
    }

    #[test]
    fn guard_js_command_ids() {
        // Catches: host-ribbon.js CHROME_META must stay in sync with CHROME_COMMANDS.
        // If this test fails, update CHROME_META in loader/lazy/host-ribbon.js to match.
        let js_ids: &[&str] = &[
            "home.paste",
            "home.paste-values",
            "home.paste-formulas",
            "home.paste-formatting",
            "home.paste-transpose",
            "home.paste-values-number",
            "home.paste-values-source",
            "home.paste-formulas-number",
            "home.paste-no-borders",
            "home.paste-column-widths",
            "home.paste-link",
            "home.paste-special",
            "home.cut",
            "home.copy",
            "home.format-painter",
            "home.format-copy",
            "home.format-paste",
            "home.font-name",
            "home.font-size",
            "home.grow-font",
            "home.shrink-font",
            "home.bold",
            "home.italic",
            "home.underline",
            "home.underline-double",
            "home.strikethrough",
            "home.borders",
            "home.borders-more",
            "home.border-bottom",
            "home.border-top",
            "home.border-left",
            "home.border-right",
            "home.border-none",
            "home.border-all",
            "home.border-outside",
            "home.border-thick-box",
            "home.border-thick-outside",
            "home.border-bottom-double",
            "home.border-thick-bottom",
            "home.border-top-bottom",
            "home.fill-color",
            "home.font-color",
            "home.font-settings",
            "home.align-top",
            "home.align-middle",
            "home.align-bottom",
            "home.orientation",
            "home.alignment-settings",
            "home.wrap-text",
            "home.align-left",
            "home.align-center",
            "home.align-right",
            "home.indent-decrease",
            "home.indent-increase",
            "home.merge-center",
            "home.merge-across",
            "home.merge-cells",
            "home.unmerge",
            "home.number-format",
            "home.number-settings",
            "home.accounting",
            "home.accounting-more",
            "home.percent",
            "home.comma",
            "home.decimal-increase",
            "home.decimal-decrease",
            "home.cf-quick",
            "home.cf-data-bar",
            "home.cf-color-scale",
            "home.cf-icon-set",
            "home.cf-new-rule",
            "home.cf-clear-selection",
            "home.cf-clear-sheet",
            "home.cf-manage",
            "home.format-as-table",
            "home.cell-styles",
            "cells.insert-split",
            "cells.delete-split",
            "cells.insert",
            "cells.delete",
            "cells.insert-rows",
            "cells.delete-rows",
            "cells.insert-columns",
            "cells.delete-columns",
            "sheet.insert",
            "sheet.delete",
            "format.row-height",
            "format.autofit-rows",
            "format.column-width",
            "format.autofit-columns",
            "format.default-width",
            "format.hide-rows",
            "format.hide-columns",
            "sheet.hide",
            "format.unhide-rows",
            "format.unhide-columns",
            "sheet.unhide",
            "sheet.rename",
            "sheet.move-copy",
            "sheet.tab-color",
            "review.protect-sheet",
            "format.lock-cell",
            "format.cells",
            "home.autosum",
            "home.autosum-average",
            "home.autosum-count",
            "home.autosum-max",
            "home.autosum-min",
            "home.autosum-more",
            "home.fill-down",
            "home.fill-right",
            "home.fill-up",
            "home.fill-left",
            "home.fill-series",
            "home.clear-all",
            "home.clear-formats",
            "home.clear-contents",
            "home.clear-comments",
            "home.clear-hyperlinks",
            "data.sort-asc",
            "data.sort-desc",
            "data.sort-custom",
            "data.filter",
            "data.filter-cell-value",
            "data.filter-clear",
            "data.filter-reapply",
            "data.validation",
            "data.text-to-columns",
            "data.remove-duplicates",
            "data.flash-fill",
            "data.subtotal",
            "data.goal-seek",
            "data.data-table",
            "data.group",
            "data.ungroup",
            "data.clear-outline",
            "data.show-detail",
            "data.hide-detail",
            "home.find",
            "home.replace",
            "home.go-to",
            "home.go-to-special",
            "home.select-formulas",
            "home.select-comments",
            "home.select-conditional",
            "home.select-constants",
            "home.select-validation",
            "file.save",
            "file.open",
            "file.new",
            "file.print",
            "file.export-pdf",
            "edit.undo",
            "edit.redo",
            "home.format-general",
            "home.format-currency",
            "home.format-percent",
            "home.format-scientific",
            "home.format-date",
            "home.format-time",
            "home.format-number",
            "home.format-long-date",
            "home.format-fraction",
            "home.format-text",
            "format.cells-font",
            "edit.insert-date",
            "edit.insert-time",
            "formulas.show-formulas",
            "edit.select-column",
            "edit.select-row",
            "sheet.previous",
            "sheet.next",
            "insert.table",
            "table.convert-to-range",
            "insert.pivot-table",
            "data.refresh-all",
            "pivot.refresh",
            "pivot.change-source",
            "pivot.field-list",
            "pivot.expand",
            "pivot.collapse",
            "pivot.group",
            "pivot.ungroup",
            "pivot.calculated-field",
            "pivot.clear",
            "pivot.remove",
            "pivot.layout",
            "pivot.subtotals",
            "pivot.grand-totals",
            "pivot.style",
            "pivot.row-headers",
            "pivot.column-headers",
            "pivot.banded-rows",
            "pivot.banded-columns",
            "insert.slicer",
            "slicer.settings",
            "slicer.header",
            "slicer.columns",
            "slicer.style",
            "slicer.sort",
            "slicer.clear",
            "slicer.multi",
            "slicer.delete",
            "insert.sparkline-line",
            "insert.sparkline-column",
            "insert.sparkline-winloss",
            "sparkline.edit-data",
            "sparkline.kind",
            "sparkline.high",
            "sparkline.low",
            "sparkline.negative",
            "sparkline.first",
            "sparkline.last",
            "sparkline.markers",
            "sparkline.axis",
            "sparkline.same-scale",
            "sparkline.color",
            "sparkline.clear",
            "sparkline.clear-group",
            "table.name",
            "table.resize",
            "table.header-row",
            "table.total-row",
            "table.filter-button",
            "table.banded-rows",
            "table.banded-columns",
            "table.first-column",
            "table.last-column",
            "insert.link",
            "insert.chart-column",
            "insert.chart-bar",
            "insert.chart-line",
            "insert.chart-pie",
            "chart.delete",
            "chart.nudge-left",
            "chart.nudge-right",
            "chart.nudge-up",
            "chart.nudge-down",
            "chart.type-column",
            "chart.type-bar",
            "chart.type-line",
            "chart.type-pie",
            "insert.chart",
            "chart.type",
            "chart.legend",
            "chart.labels",
            "chart.gridlines",
            "chart.titles",
            "chart.range",
            "chart.switch",
            "review.new-comment",
            "review.new-note",
            "review.edit-note",
            "review.delete-note",
            "review.toggle-note",
            "review.show-all-notes",
            "formulas.calculate-now",
            "edit.repeat",
            "formulas.insert-function",
            "formulas.name-manager",
            "formulas.define-name",
            "formulas.error-menu",
            "formulas.trace-precedents",
            "formulas.trace-dependents",
            "formulas.remove-arrows",
            "formulas.go-to-precedents",
            "formulas.go-to-dependents",
            "formulas.evaluate",
        ];
        for id in js_ids {
            assert!(
                CHROME_COMMANDS.iter().any(|m| m.id == *id),
                "guard_js_command_ids: \"{id}\" in host-ribbon.js but not in CHROME_COMMANDS; \
                 update one to match the other",
            );
        }
        for m in CHROME_COMMANDS {
            assert!(
                js_ids.contains(&m.id),
                "guard_js_command_ids: \"{}\" in CHROME_COMMANDS but missing from \
                 host-ribbon.js CHROME_META; add it",
                m.id,
            );
        }
    }
}
