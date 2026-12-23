// SPDX-License-Identifier: MIT
//! The names the Undo and Redo lists show for spreadsheet steps (Excel's wording): "Typing 'abc' in B2", "Bold",
//! "Insert Rows". One table, [`OP_NAMES`], names every op that can push a step; a step carries the name it was
//! given when it was made, or (for steps made by a bare op id) the table gives it one when the list is read.

use serde_json::Value;

use crate::address::format_address;
use crate::model::CellAddress;

/// Longest typed text a "Typing '...' in B2" name quotes before it is cut with an ellipsis.
const TYPING_QUOTE_MAX: usize = 30;

/// Every op that can push an undo step, with the name its step shows. Chrome commands that carry a name of their
/// own ("Fill Color", "Insert Rows") pass it straight through; this table is for the ops that arrive by id.
pub const OP_NAMES: &[(&str, &str)] = &[
    ("addComment", "Insert Comment"),
    ("addConditionalFormat", "Conditional Formatting"),
    ("addSheet", "Insert Sheet"),
    ("addTableRow", "Insert Table Row"),
    ("applyBorders", "Borders"),
    ("applyCfChanges", "Conditional Formatting"),
    ("applyColumnFilter", "Filter"),
    ("applyStyle", "Format"),
    ("applyTableFilter", "Filter"),
    ("autoFitRowHeight", "AutoFit Row Height"),
    ("clearAutoFilter", "Clear Filter"),
    ("clearConditionalFormats", "Clear Rules"),
    ("clearDataValidation", "Data Validation"),
    ("clearSparklines", "Clear Sparklines"),
    ("convertTableToRange", "Convert to Range"),
    ("convertToNumber", "Convert to Number"),
    ("createDataTable", "Data Table"),
    ("createPivotTable", "Insert PivotTable"),
    ("createTable", "Create Table"),
    ("defineName", "Define Name"),
    ("deleteCells", "Delete Cells"),
    ("deleteCfRule", "Conditional Formatting"),
    ("deleteChart", "Delete Chart"),
    ("deleteColumns", "Delete Columns"),
    ("deleteComment", "Delete Comment"),
    ("deleteNote", "Delete Note"),
    ("deleteRows", "Delete Rows"),
    ("deleteSheet", "Delete Sheet"),
    ("deleteSlicer", "Delete Slicer"),
    ("duplicateSheet", "Duplicate Sheet"),
    ("editComment", "Edit Comment"),
    ("fillRange", "Fill"),
    ("fillSeries", "Fill Series"),
    ("fillTableColumn", "Calculated Column"),
    ("flashFill", "Flash Fill"),
    ("filterByCellValue", "Filter"),
    ("formatCells", "Format Cells"),
    ("growTable", "Table AutoExpansion"),
    ("insertCells", "Insert Cells"),
    ("insertChart", "Insert Chart"),
    ("insertColumns", "Insert Columns"),
    ("insertRows", "Insert Rows"),
    ("insertSlicer", "Insert Slicer"),
    ("insertSparklines", "Insert Sparklines"),
    ("mergeCells", "Merge Cells"),
    ("moveCells", "Move Cells"),
    ("moveCfRule", "Conditional Formatting"),
    ("moveSheet", "Move Sheet"),
    ("nudgeChart", "Move Chart"),
    ("paintFormat", "Format Painter"),
    ("pasteCells", "Paste"),
    ("protectSheet", "Protect Sheet"),
    ("reapplyAutoFilter", "Reapply Filter"),
    ("refreshPivotTables", "Refresh PivotTable"),
    ("removeDuplicates", "Remove Duplicates"),
    ("removeHyperlink", "Remove Hyperlink"),
    ("removePivotTable", "Delete PivotTable"),
    ("renameSheet", "Rename Sheet"),
    ("replaceCells", "Replace"),
    ("replyToComment", "Reply to Comment"),
    ("resolveComment", "Resolve Comment"),
    ("setCellBlock", "Paste"),
    ("setCellInput", "Typing"),
    ("setCellValue", "Typing"),
    ("setCfRuleRange", "Conditional Formatting"),
    ("setChartLook", "Format Chart"),
    ("setChartBox", "Move Chart"),
    ("setChartRange", "Chart Data"),
    ("setChartTitle", "Chart Title"),
    ("setChartType", "Chart Type"),
    ("setColumnWidth", "Column Width"),
    ("setDataValidation", "Data Validation"),
    ("setDefaultColumnWidth", "Default Width"),
    ("setHidden", "Hide or Unhide"),
    ("setHyperlink", "Hyperlink"),
    ("setNote", "Edit Note"),
    ("setOutline", "Outline"),
    ("setPageLayout", "Page Setup"),
    ("setPivotTable", "PivotTable"),
    ("setPrintArea", "Set Print Area"),
    ("setPrintTitles", "Print Titles"),
    ("setRowHeight", "Row Height"),
    ("setSheetState", "Hide or Unhide Sheet"),
    ("setSheetView", "View"),
    ("setSlicer", "Slicer Settings"),
    ("setSlicerItems", "Slicer Filter"),
    ("setSparklines", "Edit Sparklines"),
    ("setTableOptions", "Table Options"),
    ("setTableStyle", "Table Style"),
    ("setTabColor", "Tab Color"),
    ("showAllNotes", "Show All Notes"),
    ("showNote", "Show/Hide Note"),
    ("showPivotDetails", "Show Details"),
    ("sortRange", "Sort"),
    ("sortTable", "Sort"),
    ("subtotal", "Subtotal"),
    ("textToColumns", "Text to Columns"),
    ("toggleAutoFilter", "Filter"),
    ("unmerge", "Unmerge Cells"),
    ("updateCfRule", "Conditional Formatting"),
];

/// The name Home's style buttons give their step (they all run the one `applyStyle` op, so the op id cannot tell
/// Bold from Italic). A style command not listed is just "Format".
const STYLE_NAMES: &[(&str, &str)] = &[
    ("home.accounting", "Accounting Number Format"),
    ("home.align-bottom", "Bottom Align"),
    ("home.align-center", "Center"),
    ("home.align-left", "Align Left"),
    ("home.align-middle", "Middle Align"),
    ("home.align-right", "Align Right"),
    ("home.align-top", "Top Align"),
    ("home.bold", "Bold"),
    ("home.comma", "Comma Style"),
    ("home.decimal-decrease", "Decrease Decimal"),
    ("home.decimal-increase", "Increase Decimal"),
    ("home.grow-font", "Increase Font Size"),
    ("home.italic", "Italic"),
    ("home.percent", "Percent Style"),
    ("home.shrink-font", "Decrease Font Size"),
    ("home.strikethrough", "Strikethrough"),
    ("home.underline", "Underline"),
    ("home.underline-double", "Double Underline"),
    ("home.wrap-text", "Wrap Text"),
];

/// The name for a Home style command: Bold for `home.bold`, a number-format name for every `home.format-*`.
pub fn style_command_label(id: &str) -> &'static str {
    if let Some((_, name)) = STYLE_NAMES.iter().find(|(c, _)| *c == id) {
        return name;
    }
    if id.starts_with("home.format-") || id.starts_with(super::commands::NUMBER_FORMAT_PREFIX) {
        return "Number Format";
    }
    "Format"
}

/// A stored label is one of two things: an op or command id, which the table names, or a name already in the app's
/// words (one of [`step_label`]'s), which passes through unchanged. Ids start in lower case (`setCellInput`,
/// `home.bold`) and names with a capital. Nothing else may be looked at: "Typing '0.1' in B2" holds typed text.
pub fn is_display_ready(label: &str) -> bool {
    label.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

/// What a list shows for a step stored under `stored`: the label itself when it is already display-ready, else the
/// table's name for that op id. `None` for a label that is neither (the caller reports it; nothing shows an id).
pub fn display_label(stored: &str) -> Option<String> {
    if is_display_ready(stored) {
        return Some(stored.to_owned());
    }
    OP_NAMES
        .iter()
        .find(|(op, _)| *op == stored)
        .map(|(_, name)| (*name).to_owned())
}

/// The name a step gets when it is made: `label` (what the caller passed) when it is display-ready, "Typing 'abc' in
/// B2" for an entered value, else the table's name for the op `id`. The raw `label` stays as the fallback so a step
/// is never made without one.
pub fn step_label(id: &str, args: &Value, label: &str) -> String {
    if matches!(id, "setCellInput" | "setCellValue") {
        if let Some(typed) = typing_label(args) {
            return typed;
        }
    }
    if let Some(name) = argument_label(id, args) {
        return name.to_owned();
    }
    display_label(label)
        .or_else(|| display_label(id))
        .unwrap_or_else(|| label.to_owned())
}

/// Ops whose arguments turn them into their own opposite: the table's one name would say the wrong thing.
fn argument_label(id: &str, args: &Value) -> Option<&'static str> {
    let off = |key: &str| args.get(key).and_then(Value::as_bool) == Some(false);
    match (id, args.get("action").and_then(Value::as_str)) {
        ("protectSheet", _) if off("protect") => Some("Unprotect Sheet"),
        ("resolveComment", _) if off("resolved") => Some("Reopen Comment"),
        ("setOutline", Some("group")) => Some("Group"),
        ("setOutline", Some("ungroup")) => Some("Ungroup"),
        _ => None,
    }
}

/// "Typing 'abc' in B2" for a value entered into one cell; clearing a cell is "Clear Contents".
fn typing_label(args: &Value) -> Option<String> {
    let num = |key: &str| args.get(key)?.as_u64().and_then(|n| u32::try_from(n).ok());
    let at = CellAddress {
        row: num("row")?,
        col: num("col")?,
    };
    let text = match args.get("text").or_else(|| args.get("value"))? {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if text.is_empty() {
        return Some("Clear Contents".to_owned());
    }
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let quoted = if flat.chars().count() > TYPING_QUOTE_MAX {
        let head: String = flat.chars().take(TYPING_QUOTE_MAX).collect();
        format!("{head}\u{2026}")
    } else {
        flat
    };
    Some(format!("Typing '{quoted}' in {}", format_address(&at)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::edit::EditError;

    #[test]
    fn catches_an_op_that_pushes_an_undo_step_with_no_name_in_the_list() {
        // Catches: an op added to the registry with no entry in OP_NAMES, so its Undo list entry shows an internal
        // id ("setChartBox") or nothing. Every op with a runner needs a name, and no name may be empty.
        let registry = crate::editor::session::editor_registry();
        let mut missing = Vec::new();
        for id in registry.ids() {
            let command = registry.get(id).expect("listed id");
            // A schema stub (an op of another format) has no runner and never pushes a step.
            let stub = matches!(
                command.run(&mut (), &Value::Null),
                Err(EditError::Unsupported { .. })
            );
            if stub {
                continue;
            }
            match display_label(id) {
                Some(name) if !name.trim().is_empty() && is_display_ready(&name) => {}
                other => missing.push(format!("{id} -> {other:?}")),
            }
        }
        assert!(missing.is_empty(), "ops with no list name: {missing:?}");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let sites = nitro_xml_opc::edit::push_sites::push_sites(&src).expect("read the sources");
        for (op, name) in OP_NAMES {
            assert!(
                registry.get(op).is_some() || sites.iter().any(|s| s.label == format!("\"{op}\"")),
                "OP_NAMES names `{op}`, which is not an op and no push site stores it"
            );
            assert!(is_display_ready(name), "`{name}` is not display-ready");
        }
    }

    #[test]
    fn catches_a_push_site_whose_stored_label_has_no_name() {
        // Catches: a step stored under an id the registry walk never sees ("growTable"), and an id that starts with a
        // capital, which would pass for a name and reach the screen.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let sites = nitro_xml_opc::edit::push_sites::push_sites(&src).expect("read the sources");
        let mut literals = 0;
        for site in &sites {
            if let Some(id) = site.label.strip_prefix('"') {
                literals += 1;
                let id = id.trim_end_matches('"');
                assert!(
                    !is_display_ready(id) && display_label(id).is_some(),
                    "{}: `{id}` has no list name",
                    site.at
                );
            } else {
                // `label` is what `step_label` built (or a caller's literal, checked here as a site of its own);
                // `id` and `op` are registry ops, named by the walk above. Anything else needs looking at.
                assert!(
                    matches!(site.label.as_str(), "label" | "id" | "op"),
                    "{}: `{}{}` stores a label this test cannot follow",
                    site.at,
                    site.call,
                    site.label
                );
            }
        }
        assert!(literals > 3, "the scan found {sites:?}");
        for id in editor_ids() {
            assert!(!is_display_ready(&id), "`{id}` would pass for a name");
        }
    }

    fn editor_ids() -> Vec<String> {
        let registry = crate::editor::session::editor_registry();
        registry.ids().into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn catches_typed_text_making_its_own_step_unnameable() {
        // Catches: "Typing '0.1234' in O5" rejected for its dot, so the whole history read fails.
        for text in [
            "",
            "0.1234",
            "a.b.c",
            "home.bold",
            "'quoted' \"twice\"",
            "h\u{e9}llo \u{2713}",
            "line\nbreak",
            &"1.5 ".repeat(40),
        ] {
            let args = serde_json::json!({ "sheet": 0, "row": 4, "col": 14, "text": text });
            let stored = step_label("setCellInput", &args, "setCellInput");
            assert_eq!(display_label(&stored), Some(stored.clone()), "{text:?}");
        }
    }

    #[test]
    fn catches_a_style_button_step_named_format_or_an_id() {
        // Catches: Bold and Italic both reading "Format" in the list (the op id is the same applyStyle), and a
        // typed value reading "setCellInput" instead of what was typed and where.
        assert_eq!(style_command_label("home.bold"), "Bold");
        assert_eq!(style_command_label("home.format-date"), "Number Format");
        let args = serde_json::json!({ "sheet": 0, "row": 1, "col": 1, "text": "abc" });
        assert_eq!(
            step_label("setCellInput", &args, "setCellInput"),
            "Typing 'abc' in B2"
        );
        assert_eq!(
            step_label("applyStyle", &Value::Null, "Fill Color"),
            "Fill Color"
        );
        assert_eq!(step_label("sortRange", &Value::Null, "sortRange"), "Sort");
    }
}
