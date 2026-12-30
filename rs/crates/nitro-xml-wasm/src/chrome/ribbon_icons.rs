// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/ui/commands/icons.ts (SHEET_ICONS) + ribbon/icon-paths.ts; changes listed in PROVENANCE.md.

//! Ribbon stroke icons: 20×20 sheet glyphs (stroke 1.5) matching upstream `xl-*` (#150 edit-chrome).

fn esc_attr(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;")
}

pub fn icon_path(name: &str) -> Option<&'static str> {
    match name {
        "paste" => Some("M7 3h6v2.5H7zM5.5 4H4v13h12V4h-1.5M7 10h6M7 13h4"),
        "cut" => Some("M5 3l7.5 9.5M15 3l-7.5 9.5M5.5 12.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM14.5 12.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z"),
        "copy" => Some("M7 6h10v11H7zM4 14V3h9"),
        "formatPainter" => Some("M4 3h10v4H4zM14 5h2v4H9v3M8 12h2v5H8z"),
        "bold" => Some("M6 3h5a3 3 0 0 1 0 6H6zM6 9h6a3.5 3.5 0 0 1 0 7H6z"),
        "italic" => Some("M9 3h6M5 17h6M12 3 8 17"),
        "underline" => Some("M6 3v6a4 4 0 0 0 8 0V3M4 17h12"),
        "strike" => Some("M3 10h14M13.5 6c-.5-1.6-2-2.5-3.6-2.5-2 0-3.4 1-3.4 2.6M6.5 14c.5 1.6 2 2.5 3.7 2.5 2.1 0 3.5-1.1 3.5-2.7"),
        "fontGrow" => Some("M2 16 6.5 4 11 16M3.6 12h5.8M15 8V3M12.5 5.5h5"),
        "fontShrink" => Some("M2 16 6.5 4 11 16M3.6 12h5.8M12.5 5.5h5"),
        "fontColor" => Some("M5 13 10 3l5 10M7 9h6M3 17h14"),
        "fillColor" => Some("M4 9l5-5 6 6-5 5zM9 4 7 2M15 10l1.5 3a1.5 1.5 0 1 1-3 0zM3 17h14"),
        // Upstream Home ribbon faces `xl-borderBottom` (not All Borders).
        "borders" | "borderBottom" => {
            Some("M3 17h14M3 3h.1M7 3h.1M11 3h.1M15 3h.1M3 7h.1M3 11h.1M17 7h.1M17 11h.1M17 3h.1")
        }
        "borderMore" => Some("M3 3h14v14H3zM3 10h14M10 3v14M13 13l4 4"),
        "borderTop" => Some("M3 3h14M3 7h.1M3 11h.1M3 17h.1M7 17h.1M11 17h.1M15 17h.1M17 7h.1M17 11h.1M17 17h.1"),
        "borderLeft" => Some("M3 3v14M7 3h.1M11 3h.1M15 3h.1M7 17h.1M11 17h.1M15 17h.1M17 3h.1M17 7h.1M17 11h.1M17 17h.1"),
        "borderRight" => Some("M17 3v14M3 3h.1M7 3h.1M11 3h.1M15 3h.1M3 7h.1M3 11h.1M3 17h.1M7 17h.1M11 17h.1M15 17h.1"),
        "borderNone" => Some("M3 3h.1M7 3h.1M11 3h.1M15 3h.1M17 3h.1M3 7h.1M17 7h.1M3 11h.1M17 11h.1M3 17h.1M7 17h.1M11 17h.1M15 17h.1M17 17h.1"),
        "borderAll" => Some("M3 3h14v14H3zM3 10h14M10 3v14"),
        "borderOutside" => Some("M3 3h14v14H3zM10 7h.1M10 10h.1M10 13h.1M7 10h.1M13 10h.1"),
        "borderDouble" => Some("M3 3h.1M7 3h.1M11 3h.1M15 3h.1M17 3h.1M3 7h.1M17 7h.1M3 11h.1M17 11h.1M3 15h14M3 18h14"),
        "borderThickBottom" => Some("M3 3h.1M7 3h.1M11 3h.1M15 3h.1M17 3h.1M3 7h.1M17 7h.1M3 11h.1M17 11h.1M3 16h14M3 17.5h14"),
        "borderTopBottom" => Some("M3 3h14M3 17h14M3 7h.1M17 7h.1M3 11h.1M17 11h.1"),
        "borderThickBox" => Some("M3 3h14v14H3zM5 5h10v10H5z"),
        "alignTop" => Some("M3 3h14M7 6h6M7 9h6M10 9v6"),
        "alignMiddle" => Some("M3 10h14M7 5h6M7 15h6M10 2v4M10 14v4"),
        "alignBottom" => Some("M3 17h14M7 14h6M7 11h6M10 11V5"),
        "alignLeft" => Some("M3 4h14M3 8h9M3 12h14M3 16h9"),
        "alignCenter" => Some("M3 4h14M5.5 8h9M3 12h14M5.5 16h9"),
        "alignRight" => Some("M3 4h14M8 8h9M3 12h14M8 16h9"),
        "outdent" => Some("M8 4h9M8 8h9M8 12h9M8 16h9M6 7.5 3 10l3 2.5"),
        "indent" => Some("M8 4h9M8 8h9M8 12h9M8 16h9M3 7.5 6 10l-3 2.5"),
        "orientation" => Some("M4 16 9 4l3 7M5.5 12h5M13 16l4-4M17 16v-4h-4"),
        "wrapText" => Some("M3 4h14M3 9h11a2.5 2.5 0 0 1 0 5h-3M12.5 12 11 14l1.5 2M3 14h5"),
        "mergeCenter" => Some("M2 4h16v12H2zM5 10h10M7 8l-2 2 2 2M13 8l2 2-2 2"),
        "sum" => Some("M15 4H5l5 6-5 6h10"),
        "fill" => Some("M4 3h12v5H4zM10 10v7M7 14l3 3 3-3"),
        "textToColumns" => Some("M3 5h6M3 8h4M3 11h6M3 14h3M12 4v12M15 5h3M15 8h2M15 11h3M15 14h2"),
        "flashFill" => Some("M3 3h6v14H3zM3 8h6M3 12h6M15 2l-4 8h3l-2 8 6-10h-3l2-6z"),
        "removeDuplicates" => Some("M3 3h9v3H3zM3 8h9v3H3zM3 13h6v3H3zM13 12l4 4M17 12l-4 4"),
        "subtotal" => Some("M3 4h14M3 7h14M3 10.5h14M3 14h14M3 17h14"),
        "groupLines" => Some("M8 4h9M8 8h9M8 12h9M8 16h9M5 5H3v7h2M3 16h2"),
        "ungroupLines" => Some("M8 4h9M8 8h9M8 12h9M8 16h9M2 7l3 3M5 7l-3 3"),
        "whatIf" => Some("M3 4h14v12H3zM3 8h14M8 4v12M11 12h.01M11 10.5c0-1 2.5-1 2.5.3 0 1-1.2 1-1.2 2"),
        "sparkline" => Some("M3 15l4-6 3 4 4-8 3 5"),
        "protect" => Some("M3 3h14v5M3 8h7M3 3v13h6M8 3v13M11 12h7v5h-7zM12.5 12v-1.5a2 2 0 0 1 4 0V12"),
        "sortFilter" => Some("M5 4v12M2.5 13.5 5 16l2.5-2.5M10 5h7l-2.8 3.5V13l-1.4 1V8.5z"),
        "find" => Some("M3 8.5a5.5 5.5 0 1 0 11 0 5.5 5.5 0 1 0-11 0M13 13l4 4"),
        "conditional" => Some("M3 3h14v14H3zM3 8h14M3 13h14M8 3v14M10 10h5M10 15h3"),
        "formatTable" => Some("M3 3h14v14H3zM3 7h14M3 11h14M3 15h14M8 3v14"),
        "cellStyles" => Some("M3 5h14v10H3zM6 9h4M6 12h8M13 7v.1"),
        "insertCells" => Some("M3 3h10v10H3zM3 8h10M8 3v10M15 12v6M12 15h6"),
        "deleteCells" => Some("M3 3h10v10H3zM3 8h10M8 3v10M13 13l4.5 4.5M17.5 13 13 17.5"),
        "formatCells" => Some("M3 3h10v10H3zM3 8h10M8 3v10M12 17l1-3 4-4 2 2-4 4z"),
        "percent" => Some("M15 5 5 15M6.5 4.5a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM13.5 11.5a2 2 0 1 0 0 4 2 2 0 0 0 0-4z"),
        "comma" => Some("M9 13.5h1.5v1.5c0 1.5-.8 2.5-2 3"),
        "decimalIncrease" => Some("M3 14h.1M6 11a2 2 0 1 1 4 0v3a2 2 0 1 1-4 0zM12 12h5M15 10l2 2-2 2"),
        "decimalDecrease" => Some("M3 14h.1M6 11a2 2 0 1 1 4 0v3a2 2 0 1 1-4 0zM12 12h5M14 10l-2 2 2 2"),
        "accounting" => Some("M3 5h14v10H3zM10 7v6M11.8 8.3c-.3-.5-1-.8-1.8-.8-1 0-1.7.5-1.7 1.2 0 1.6 3.5.8 3.5 2.5 0 .7-.8 1.3-1.8 1.3-.8 0-1.5-.3-1.9-.9"),
        "numberFormat" => Some("M3 4h14v12H3zM6 8h1v4M10 8h3l-2 4M15 8h.1M15 12h.1"),
        "clear" => Some("M3 16l3-1 8.5-8.5-2-2L4 13zM11 6l2 2M12 17h6"),
        "caret" => Some("M7 10l5 5 5-5"),
        "launcher" => Some("M14 4h6v6 M20 4l-7 7 M10 6H5v13h13v-5"),
        "pasteValues" => Some("M7 3h6v2.5H7zM5.5 4H4v13h12V4h-1.5M8 10h2v4M12 10h2v4"),
        "pasteFormulas" => Some("M7 3h6v2.5H7zM5.5 4H4v13h12V4h-1.5M8 14l2-5 2 5M8.5 12.5h3"),
        "pasteFormatting" => Some("M7 3h6v2.5H7zM5.5 4H4v13h12V4h-1.5M7.5 14l5-5 2 2-5 5z"),
        "pasteTranspose" => Some("M4 5h6v6H4zM10 11h6v6h-6zM13 5h4v4M17 5l-3 3"),
        "pasteSpecial" => Some("M7 3h6v2.5H7zM5.5 4H4v13h12V4h-1.5M10 9v5M7.5 11.5h5"),
        "mergeAcross" => Some("M2 4h16v12H2zM5 10h10M13 8l2 2-2 2"),
        "mergeCells" => Some("M2 4h16v12H2zM6 8h8v4H6z"),
        "unmerge" => Some("M2 4h16v12H2zM10 4v12M2 10h16"),
        "cfDataBar" => Some("M3 3h14v14H3zM5 6h10M5 10h7M5 14h4"),
        "cfColorScale" => Some("M3 3h14v14H3zM3 8h14M3 12h14"),
        "cfIconSet" => Some("M5 6a1.5 1.5 0 1 0 0 .1M5 10a1.5 1.5 0 1 0 0 .1M5 14a1.5 1.5 0 1 0 0 .1M9 6h6M9 10h6M9 14h6"),
        "insertRows" => Some("M3 5h14v4H3zM3 12h14M10 11v6M7 14h6"),
        "insertCols" => Some("M5 3h4v14H5zM12 3v14M11 10h6M14 7v6"),
        "deleteRows" => Some("M3 5h14v4H3zM12 12l4 4M16 12l-4 4"),
        "deleteCols" => Some("M5 3h4v14H5zM12 12l4 4M16 12l-4 4"),
        "sheetTab" => Some("M3 5h14v10H3zM6 15v2h8v-2"),
        "sheetInsert" => Some("M3 4h10v12H3zM15 11v6M12 14h6"),
        "sheetDelete" => Some("M3 4h10v12H3zM12 12l5 5M17 12l-5 5"),
        "rowHeight" => Some("M4 5h12M4 15h12M10 6v8M8 8l2-2 2 2M8 12l2 2 2-2"),
        "colWidth" => Some("M5 4v12M15 4v12M6 10h8M8 8l-2 2 2 2M12 8l2 2-2 2"),
        "hide" => Some("M3 10s3-5 7-5 7 5 7 5-3 5-7 5-7-5-7-5zM4 4l12 12"),
        "unhide" => Some("M3 10s3-5 7-5 7 5 7 5-3 5-7 5-7-5-7-5zM10 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4z"),
        "lock" => Some("M5 9h10v8H5zM7 9V6.5a3 3 0 0 1 6 0V9"),
        "fillDown" => Some("M10 4v11M6 11l4 4 4-4M4 17h12"),
        "fillRight" => Some("M4 10h11M11 6l4 4-4 4M17 4v12"),
        "fillUp" => Some("M10 16V5M6 9l4-4 4 4M4 3h12"),
        "fillLeft" => Some("M16 10H5M9 6l-4 4 4 4M3 4v12"),
        "sortAsc" => Some("M5 4v12M2.5 13.5 5 16l2.5-2.5M11 9l2-5 2 5M11.5 7.5h3M11 16h4l-4-4h4"),
        "sortDesc" => Some("M5 4v12M2.5 13.5 5 16l2.5-2.5M11 4h4l-4 4h4M11 16l2-5 2 5M11.5 14.5h3"),
        "filter" => Some("M3 4h14l-5.5 6.5V16l-3 1.5v-7z"),
        "goTo" => Some("M4 10h11M11 6l4 4-4 4M16 4v12"),
        "comment" => Some("M3 4h14v9H8l-4 3v-3H3z"),
        _ => None,
    }
}

pub fn command_icon(command: &str) -> Option<&'static str> {
    match command {
        "home.paste" => icon_path("paste"),
        "home.paste-values" => icon_path("pasteValues"),
        "home.paste-formulas" => icon_path("pasteFormulas"),
        "home.paste-formatting" => icon_path("pasteFormatting"),
        "home.paste-transpose" => icon_path("pasteTranspose"),
        "home.paste-values-number" => icon_path("pasteValues"),
        "home.paste-values-source" => icon_path("pasteValues"),
        "home.paste-formulas-number" => icon_path("pasteFormulas"),
        "home.paste-no-borders" => icon_path("paste"),
        "home.paste-column-widths" => icon_path("paste"),
        "home.paste-link" => icon_path("paste"),
        "home.paste-special" => icon_path("pasteSpecial"),
        "home.cut" => icon_path("cut"),
        "home.copy" => icon_path("copy"),
        "home.format-painter" => icon_path("formatPainter"),
        "home.grow-font" => icon_path("fontGrow"),
        "home.shrink-font" => icon_path("fontShrink"),
        "home.bold" => icon_path("bold"),
        "home.italic" => icon_path("italic"),
        "home.underline" | "home.underline-double" => icon_path("underline"),
        "home.strikethrough" => icon_path("strike"),
        "home.borders" => icon_path("borderBottom"),
        "home.borders-more" => icon_path("borderMore"),
        "home.border-bottom" => icon_path("borderBottom"),
        "home.border-top" => icon_path("borderTop"),
        "home.border-left" => icon_path("borderLeft"),
        "home.border-right" => icon_path("borderRight"),
        "home.border-none" => icon_path("borderNone"),
        "home.border-all" => icon_path("borderAll"),
        "home.border-outside" => icon_path("borderOutside"),
        "home.border-thick-box" | "home.border-thick-outside" => icon_path("borderThickBox"),
        "home.border-bottom-double" => icon_path("borderDouble"),
        "home.border-thick-bottom" => icon_path("borderThickBottom"),
        "home.border-top-bottom" => icon_path("borderTopBottom"),
        "home.fill-color" => icon_path("fillColor"),
        "home.font-color" => icon_path("fontColor"),
        "home.font-settings" | "home.alignment-settings" | "home.number-settings" => {
            icon_path("launcher")
        }
        "home.align-top" => icon_path("alignTop"),
        "home.align-middle" => icon_path("alignMiddle"),
        "home.align-bottom" => icon_path("alignBottom"),
        "home.orientation" => icon_path("orientation"),
        "home.align-left" => icon_path("alignLeft"),
        "home.align-center" => icon_path("alignCenter"),
        "home.align-right" => icon_path("alignRight"),
        "home.indent-decrease" => icon_path("outdent"),
        "home.indent-increase" => icon_path("indent"),
        "home.merge-center" => icon_path("mergeCenter"),
        "home.merge-across" => icon_path("mergeAcross"),
        "home.merge-cells" => icon_path("mergeCells"),
        "home.unmerge" => icon_path("unmerge"),
        "home.wrap-text" => icon_path("wrapText"),
        "home.autosum"
        | "home.autosum-average"
        | "home.autosum-count"
        | "home.autosum-max"
        | "home.autosum-min"
        | "home.autosum-more"
        | "home.select-formulas" => icon_path("sum"),
        "home.percent" => icon_path("percent"),
        "home.comma" => icon_path("comma"),
        "home.decimal-increase" => icon_path("decimalIncrease"),
        "home.decimal-decrease" => icon_path("decimalDecrease"),
        "home.accounting" => icon_path("accounting"),
        "home.number-format" => icon_path("numberFormat"),
        "cells.insert-split" | "cells.insert" => icon_path("insertCells"),
        "cells.insert-rows" => icon_path("insertRows"),
        "cells.insert-columns" => icon_path("insertCols"),
        "sheet.insert" => icon_path("sheetInsert"),
        "cells.delete-split" | "cells.delete" => icon_path("deleteCells"),
        "cells.delete-rows" => icon_path("deleteRows"),
        "cells.delete-columns" => icon_path("deleteCols"),
        "sheet.delete" => icon_path("sheetDelete"),
        "home.format-as-table" => icon_path("formatTable"),
        "home.cell-styles" => icon_path("cellStyles"),
        "home.cf-quick" | "home.cf-new-rule" | "home.cf-manage" | "home.select-conditional" => {
            icon_path("conditional")
        }
        "home.cf-data-bar" => icon_path("cfDataBar"),
        "home.cf-color-scale" => icon_path("cfColorScale"),
        "home.cf-icon-set" => icon_path("cfIconSet"),
        "home.cf-clear-selection" | "home.cf-clear-sheet" => icon_path("clear"),
        "format.row-height" | "format.autofit-rows" => icon_path("rowHeight"),
        "format.column-width" | "format.autofit-columns" | "format.default-width" => {
            icon_path("colWidth")
        }
        "format.hide-rows" | "format.hide-columns" | "sheet.hide" => icon_path("hide"),
        "format.unhide-rows" | "format.unhide-columns" | "sheet.unhide" => icon_path("unhide"),
        "sheet.rename" | "sheet.move-copy" | "sheet.tab-color" => icon_path("sheetTab"),
        "review.protect-sheet" => icon_path("protect"),
        id if id.contains("sparkline") => icon_path("sparkline"),
        "format.lock-cell" => icon_path("lock"),
        "format.cells" | "home.select-constants" | "home.select-validation" => {
            icon_path("formatCells")
        }
        "home.fill-down" => icon_path("fillDown"),
        "home.fill-right" => icon_path("fillRight"),
        "home.fill-up" => icon_path("fillUp"),
        "home.fill-left" => icon_path("fillLeft"),
        "home.fill-series" => icon_path("fill"),
        "home.clear-all"
        | "home.clear-formats"
        | "home.clear-contents"
        | "home.clear-comments"
        | "home.clear-hyperlinks" => icon_path("clear"),
        "data.sort-asc" => icon_path("sortAsc"),
        "data.sort-desc" => icon_path("sortDesc"),
        "data.sort-custom" => icon_path("sortFilter"),
        "data.filter" | "data.filter-cell-value" | "data.filter-clear" | "data.filter-reapply" => {
            icon_path("filter")
        }
        "data.validation" => icon_path("validation"),
        "data.text-to-columns" => icon_path("textToColumns"),
        "data.remove-duplicates" => icon_path("removeDuplicates"),
        "data.flash-fill" => icon_path("flashFill"),
        "data.subtotal" => icon_path("subtotal"),
        "data.group" | "data.show-detail" => icon_path("groupLines"),
        "data.ungroup" | "data.clear-outline" | "data.hide-detail" => icon_path("ungroupLines"),
        "data.goal-seek" | "data.data-table" => icon_path("whatIf"),
        "home.find" | "home.replace" | "home.go-to" => icon_path("find"),
        "home.go-to-special" => icon_path("goTo"),
        "home.select-comments" => icon_path("comment"),
        _ => None,
    }
}

pub fn menu_icon(label: &str) -> Option<&'static str> {
    match label {
        "Orientation" => icon_path("orientation"),
        "Conditional Formatting" => icon_path("conditional"),
        "Format" => icon_path("formatCells"),
        "Fill" => icon_path("fill"),
        "Clear" => icon_path("clear"),
        "Sort & Filter" => icon_path("sortFilter"),
        "Find & Select" => icon_path("find"),
        _ => None,
    }
}

pub fn ribbon_icon_svg(path: &str, size: u32, icon_name: &str) -> String {
    // caret/launcher stay on the 24-grid; sheet command glyphs are 20×20 / stroke 1.5.
    let (vb, sw) = if icon_name == "caret" || icon_name == "launcher" {
        ("0 0 24 24", "1.7")
    } else {
        ("0 0 20 20", "1.5")
    };
    format!(
        "<svg class=\"ribbon-icon\" width=\"{size}\" height=\"{size}\" viewBox=\"{vb}\" aria-hidden=\"true\" data-icon=\"{name}\"><path d=\"{d}\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"{sw}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>",
        size = size,
        vb = vb,
        sw = sw,
        name = esc_attr(icon_name),
        d = path,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::ribbon::{all_ribbon_command_ids, all_ribbon_menu_labels};

    #[test]
    fn catches_every_ribbon_command_maps_to_non_placeholder_icon() {
        // Catches: any ribbon button, menu item, or launcher missing from command_icon or falling back to caret.
        let caret = icon_path("caret").expect("caret icon");
        let missing: Vec<&str> = all_ribbon_command_ids()
            .into_iter()
            .filter(|id| match command_icon(id) {
                None => true,
                Some(p) => p == caret,
            })
            .collect();
        assert!(
            missing.is_empty(),
            "ribbon commands missing real icons in ribbon_icons::command_icon: {missing:?}"
        );
        for lbl in all_ribbon_menu_labels() {
            let p = menu_icon(lbl);
            assert!(
                p.is_some() && p != Some(caret),
                "ribbon menu {lbl:?} missing real icon in ribbon_icons::menu_icon"
            );
        }
    }
}
