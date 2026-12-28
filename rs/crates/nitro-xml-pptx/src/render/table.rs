// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/dom/elements/table.ts; changes in PROVENANCE.md.

use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_style, set_text_content};
use super::font_substitution::substitute_font_family_stack;
use super::shape_autofit_resize::queue_text_extent_read;
use super::text::append_bullet_marker;
use crate::slide::DumpElement;
use crate::table::TableData;
use crate::table_cell_text::ListKind;

/// HTML `<table>` from parsed `a:tbl` cells. Merged continuation cells are skipped.
pub fn paint<I: StringIntern>(ctx: &mut PaintContext<'_, I>, el: &DumpElement, parent: u32) {
    let id = create_child(ctx, parent, "div");
    position_box(ctx, id, el.x, el.y, el.width, el.height);
    set_attr(ctx, id, "data-pptx-element", "true");
    set_attr(ctx, id, "data-element-id", &el.id);
    set_attr(ctx, id, "data-pptx-kind", "table");
    // Upstream `elementContainerHeightStyle`: `a:tr/@h` is a minimum, so the frame grows with its rows.
    set_style(ctx, id, "height", "auto");
    set_style(
        ctx,
        id,
        "min-height",
        &format!("{}px", el.height.max(0.0).round()),
    );
    set_style(ctx, id, "overflow", "hidden");
    if let Some(data) = &el.table_data {
        paint_grid(ctx, id, &el.id, data);
    } else {
        paint_row_count_fallback(ctx, id, el.table_row_count.unwrap_or(1));
    }
    // Rows grown by their text take the table past its stored height; a click there is still on the table.
    queue_text_extent_read(ctx, el, id);
    ctx.view_ir.push_painted("table", el, None);
}

fn paint_grid<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    parent: u32,
    table_id: &str,
    data: &TableData,
) {
    let table = create_child(ctx, parent, "table");
    set_style(ctx, table, "width", "100%");
    set_style(ctx, table, "height", "100%");
    set_style(ctx, table, "border-collapse", "collapse");
    set_style(ctx, table, "table-layout", "fixed");
    // The theme's body font, as shape text; the visual Liberation pin when the theme names none.
    let stack = data.default_font_family.as_deref().map_or_else(
        || "\"Liberation Sans\", Arial, sans-serif".to_owned(),
        |face| substitute_font_family_stack(Some(face)),
    );
    set_style(ctx, table, "font-family", &stack);
    // Upstream `defaultCellFontSize` from master `p:otherStyle` lvl1 (commonly 18pt).
    if let Some(pt) = data.default_cell_font_size_pt.filter(|p| *p > 0.0) {
        let s = format!("{pt:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned();
        set_style(ctx, table, "font-size", &format!("{s}pt"));
    }
    set_style(ctx, table, "color", "#111827");
    append_colgroup(ctx, table, &data.column_widths);
    let tbody = create_child(ctx, table, "tbody");
    for (row_index, row) in data.rows.iter().enumerate() {
        let tr = create_child(ctx, tbody, "tr");
        if let Some(height) = row.height_px.filter(|h| *h > 0.0) {
            set_style(ctx, tr, "height", &px(height));
        }
        for (cell_index, cell) in row.cells.iter().enumerate() {
            if cell.h_merge || cell.v_merge {
                continue;
            }
            let td = create_child(ctx, tr, "td");
            set_attr(ctx, td, "data-row-index", &row_index.to_string());
            set_attr(ctx, td, "data-cell-index", &cell_index.to_string());
            if cell.grid_span > 1 {
                set_attr(ctx, td, "colspan", &cell.grid_span.to_string());
            }
            if cell.row_span > 1 {
                set_attr(ctx, td, "rowspan", &cell.row_span.to_string());
            }
            set_style(ctx, td, "position", "relative");
            set_style(ctx, td, "padding", "4.8px 9.6px");
            set_style(ctx, td, "vertical-align", "top");
            set_style(ctx, td, "white-space", "pre-wrap");
            set_style(ctx, td, "word-break", "break-word");
            set_style(ctx, td, "overflow-wrap", "break-word");
            set_style(ctx, td, "line-height", "1.2");
            set_style(ctx, td, "box-sizing", "border-box");
            if let Some(fill) = &cell.fill {
                set_style(ctx, td, "background-color", fill);
            }
            if let Some(color) = &cell.text_color {
                set_style(ctx, td, "color", color);
            }
            if cell.font_bold {
                set_style(ctx, td, "font-weight", "700");
            }
            if cell.border.is_empty() {
                set_style(ctx, td, "border", "1px solid #999999");
            } else {
                let sides = [
                    ("border-top", &cell.border.top),
                    ("border-bottom", &cell.border.bottom),
                    ("border-left", &cell.border.left),
                    ("border-right", &cell.border.right),
                ];
                for (prop, css) in sides {
                    if let Some(css) = css {
                        set_style(ctx, td, prop, css);
                    }
                }
            }
            apply_cell_style(ctx, td, &cell.rich.style);
            // The cell with the caret shows the marker of an empty bulleted paragraph (a cell id is `<table>#<row>,<col>`).
            let edited = !cell.rich.edit_markers.is_empty()
                && ctx.is_text_edited(&format!("{table_id}#{row_index},{cell_index}"));
            append_cell_text(ctx, td, cell, edited);
        }
    }
}

/// `cellStyleToCss` for the text-derived cell style (laid over the table-style band).
fn apply_cell_style<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    td: u32,
    style: &crate::table_cell_text::CellTextStyle,
) {
    if let Some(f) = &style.font_family {
        set_style(ctx, td, "font-family", f);
    }
    if let Some(pt) = style.font_size.filter(|p| *p != 0.0) {
        set_style(ctx, td, "font-size", &format!("{pt}pt"));
    }
    if style.bold {
        set_style(ctx, td, "font-weight", "bold");
    }
    if style.italic {
        set_style(ctx, td, "font-style", "italic");
    }
    if style.underline {
        set_style(ctx, td, "text-decoration-line", "underline");
    }
    if let Some(c) = &style.color {
        set_style(ctx, td, "color", c);
    }
    if let Some(a) = style.align {
        set_style(ctx, td, "text-align", a);
    }
    if let Some(v) = style.v_align {
        set_style(ctx, td, "vertical-align", v);
    }
    for (prop, v) in [
        ("padding-left", style.padding[0]),
        ("padding-top", style.padding[1]),
        ("padding-right", style.padding[2]),
        ("padding-bottom", style.padding[3]),
    ] {
        if let Some(v) = v {
            set_style(ctx, td, prop, &format!("{v}px"));
        }
    }
}

/// `appendCellText`: paragraph blocks, then plain runs, then the flattened text.
fn append_cell_text<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    td: u32,
    cell: &crate::table::TableCell,
    edited: bool,
) {
    let blocks = if edited {
        crate::table_cell_text::paragraph_blocks_while_edited(&cell.rich, &cell.text)
    } else {
        crate::table_cell_text::paragraph_blocks(&cell.rich, &cell.text)
    };
    if let Some(blocks) = blocks {
        for block in blocks {
            let div = create_child(ctx, td, "div");
            set_attr(ctx, div, "class", "pptxv-table-para");
            set_style(ctx, div, "display", "block");
            for (k, v) in &block.css {
                set_style(ctx, div, k, v);
            }
            if let Some(list) = block.list {
                // The caret code reads the list a paragraph is in (and its level) off the painted block.
                let kind = match list.kind {
                    ListKind::Bullet => "bullet",
                    ListKind::Numbered => "numbered",
                    ListKind::None => "none",
                };
                set_attr(ctx, div, "data-pptx-list-kind", kind);
                set_attr(ctx, div, "data-pptx-list-level", &list.level.to_string());
            }
            if let Some(marker) = &block.marker {
                let span = append_bullet_marker(ctx, div, &marker.text, marker.indent_px);
                if let Some(face) = &marker.font_family {
                    set_style(
                        ctx,
                        span,
                        "font-family",
                        &substitute_font_family_stack(Some(face)),
                    );
                    // As in shape text: a marker in another font must not make the line taller.
                    if marker.size_pct.is_none_or(|pct| pct <= 100.0) {
                        set_style(ctx, span, "line-height", "0");
                    }
                }
                if let Some(pct) = marker.size_pct {
                    set_style(ctx, span, "font-size", &format!("{pct}%"));
                }
                if let Some(color) = &marker.color {
                    set_style(ctx, span, "color", color);
                }
            }
            for run in &block.runs {
                append_run(ctx, div, run, block.exact_spacing);
            }
            if block.ends_in_break {
                append_empty_line(ctx, div);
            }
        }
        return;
    }
    match cell.rich.runs.as_ref().filter(|r| !r.is_empty()) {
        None => {
            let span = create_child(ctx, td, "span");
            if cell.text.is_empty() {
                // The painter's stand-in for an empty cell (it keeps the row's height). It holds no text, and says so:
                // a cell whose text is one space is a run, so the two never look alike to the caret code.
                set_attr(ctx, span, "data-pptx-empty-cell", "1");
                set_text_content(ctx, span, " ");
            } else {
                set_attr(ctx, span, "class", "pptxv-table-run");
                set_text_content(ctx, span, cell.text.as_str());
            }
        }
        Some(runs) => {
            for (i, run) in runs.iter().enumerate() {
                let last = runs.get(i + 1).is_none_or(|next| next.is_paragraph_break);
                if run.is_paragraph_break {
                    let div = create_child(ctx, td, "div");
                    set_attr(ctx, div, "class", "pptxv-table-para-break");
                    set_style(ctx, div, "display", "block");
                    set_style(ctx, div, "height", "0");
                } else {
                    append_run(ctx, td, run, false);
                    if run.is_line_break && last {
                        append_empty_line(ctx, td);
                    }
                }
            }
        }
    }
}

/// The empty line after a paragraph's trailing line break, as in shape text: HTML draws none after a trailing `<br>`. The
/// caret code knows it by its attribute and does not count it.
fn append_empty_line<I: StringIntern>(ctx: &mut PaintContext<'_, I>, parent: u32) {
    let eol = create_child(ctx, parent, "br");
    set_attr(ctx, eol, "data-pptx-eol", "");
}

fn append_run<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    parent: u32,
    run: &crate::table_cell_text::CellRun,
    exact_spacing: bool,
) {
    if run.is_line_break {
        create_child(ctx, parent, "br");
        return;
    }
    let span = create_child(ctx, parent, "span");
    set_attr(ctx, span, "class", "pptxv-table-run");
    if run.is_field && !run.text.is_empty() {
        set_attr(ctx, span, "data-pptx-field", "1");
    }
    set_style(ctx, span, "position", "relative");
    for (k, v) in crate::table_cell_text::run_css(run, exact_spacing) {
        set_style(ctx, span, k, &v);
    }
    set_text_content(ctx, span, &run.text);
}

fn append_colgroup<I: StringIntern>(ctx: &mut PaintContext<'_, I>, table: u32, widths: &[f64]) {
    if widths.is_empty() {
        return;
    }
    let colgroup = create_child(ctx, table, "colgroup");
    for width in widths {
        let col = create_child(ctx, colgroup, "col");
        set_style(ctx, col, "width", &format!("{:.2}%", width * 100.0));
    }
}

fn paint_row_count_fallback<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    parent: u32,
    rows: usize,
) {
    let table = create_child(ctx, parent, "table");
    set_style(ctx, table, "width", "100%");
    set_style(ctx, table, "height", "100%");
    set_style(ctx, table, "border-collapse", "collapse");
    for r in 0..rows.clamp(1, 12) {
        let tr = create_child(ctx, table, "tr");
        let td = create_child(ctx, tr, "td");
        set_style(ctx, td, "border", "1px solid #999");
        set_attr(ctx, td, "data-row", &r.to_string());
    }
}

fn px(v: f64) -> String {
    if (v - v.round()).abs() < 0.001 {
        format!("{}px", v.round() as i64)
    } else {
        format!("{v:.2}px")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use nitro_xml_render::measure::{LayoutReadBatch, MeasureBatch, OutlineBatch};
    use nitro_xml_render::CommandBuffer;

    use super::super::context::{PaintContext, StringIntern};
    use super::super::view_ir::ViewIrCollector;
    use super::paint;
    use crate::presentation::Presentation;

    struct Intern(Vec<String>);

    impl StringIntern for Intern {
        fn intern(&mut self, s: &str) -> u32 {
            if let Some(i) = self.0.iter().position(|existing| existing == s) {
                return i as u32;
            }
            self.0.push(s.to_owned());
            (self.0.len() - 1) as u32
        }
    }

    /// Paint the fixture table with every cell reset to `text` (no runs), and return the strings the painter interned.
    fn painted_strings_with_cell_text(text: &str) -> Vec<String> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/upstream/pptx/b2aa81e78d15_ribbon-galleries.pptx");
        let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
        let mut pres = Presentation::open(&bytes).unwrap();
        let mut table = pres
            .slide(0)
            .unwrap()
            .elements
            .iter()
            .find(|el| el.type_ == "table")
            .expect("table element")
            .clone();
        for cell in table
            .table_data
            .as_mut()
            .expect("parsed a:tbl")
            .rows
            .iter_mut()
            .flat_map(|row| row.cells.iter_mut())
        {
            cell.text = text.to_owned();
            cell.rich.runs = None;
            cell.rich.paragraphs = None;
        }
        let mut buffer = CommandBuffer::new();
        let mut intern = Intern(Vec::new());
        let mut measure = MeasureBatch::default();
        let mut outlines = OutlineBatch::default();
        let mut layout_reads = LayoutReadBatch::default();
        let mut view_ir = ViewIrCollector::default();
        let scheme = BTreeMap::new();
        let mut sp_autofit = crate::render::SpAutofitPaintState::default();
        let slide_autofit = sp_autofit.slide_mut(0);
        let mut ctx = PaintContext::new(
            &mut buffer,
            &mut intern,
            &mut measure,
            &mut outlines,
            &mut layout_reads,
            &mut view_ir,
            1.0,
            960.0,
            540.0,
            &scheme,
            0,
            crate::render::FieldSubstitutionContext::default(),
            slide_autofit,
        );
        paint(&mut ctx, &table, 1);
        intern.0
    }

    #[test]
    fn catches_cell_text_with_no_font_of_its_own_ignoring_the_theme() {
        // Catches: a table's text drawn in Liberation Sans / Arial whatever the theme's body font is (here Calibri).
        let strings = painted_strings_with_cell_text("x");
        assert!(strings.iter().any(|s| s.contains("Calibri")), "{strings:?}");
        assert!(!strings
            .iter()
            .any(|s| s == "\"Liberation Sans\", Arial, sans-serif"));
    }

    #[test]
    fn catches_a_cell_holding_one_space_painting_like_the_empty_cell_stand_in() {
        // Catches: a cell whose text is one space painting the same span as an empty cell, so the caret code reads it as no text.
        let empty = painted_strings_with_cell_text("");
        assert!(empty.iter().any(|s| s == "data-pptx-empty-cell"));
        let space = painted_strings_with_cell_text(" ");
        assert!(
            !space.iter().any(|s| s == "data-pptx-empty-cell"),
            "a one-space cell carries the empty-cell mark"
        );
        assert!(space.iter().any(|s| s == "pptxv-table-run"));
    }

    #[test]
    fn gallery_table_paints_cell_labels() {
        // Catches: pptx table paints empty rows so gallery table cells never show 1A..3C.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/upstream/pptx/b2aa81e78d15_ribbon-galleries.pptx");
        let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
        let mut pres = Presentation::open(&bytes).unwrap();
        let slide = pres.slide(0).unwrap();
        let table = slide
            .elements
            .iter()
            .find(|el| el.type_ == "table")
            .expect("table element");
        let data = table.table_data.as_ref().expect("parsed a:tbl");
        let labels: Vec<&str> = data
            .rows
            .iter()
            .flat_map(|row| row.cells.iter().map(|cell| cell.text.as_str()))
            .collect();
        assert_eq!(
            labels,
            ["1A", "1B", "1C", "2A", "2B", "2C", "3A", "3B", "3C"]
        );
        assert!(
            data.rows
                .iter()
                .flat_map(|row| &row.cells)
                .all(|cell| cell.fill.as_deref() == Some("#DAE3F3")),
            "pale blue whole-table fill, got {:?}",
            data.rows
                .first()
                .and_then(|row| row.cells.first())
                .and_then(|cell| cell.fill.clone())
        );
        assert!(
            slide.elements.iter().any(|el| el.type_ == "chart"),
            "chart graphic frame is an element; other_kinds={:?}",
            slide.other_kinds
        );

        let mut buffer = CommandBuffer::new();
        let mut intern = Intern(Vec::new());
        let mut measure = MeasureBatch::default();
        let mut outlines = OutlineBatch::default();
        let mut layout_reads = LayoutReadBatch::default();
        let mut view_ir = ViewIrCollector::default();
        let scheme = BTreeMap::new();
        let mut sp_autofit = crate::render::SpAutofitPaintState::default();
        let slide_autofit = sp_autofit.slide_mut(0);
        let mut ctx = PaintContext::new(
            &mut buffer,
            &mut intern,
            &mut measure,
            &mut outlines,
            &mut layout_reads,
            &mut view_ir,
            1.0,
            960.0,
            540.0,
            &scheme,
            0,
            crate::render::FieldSubstitutionContext::default(),
            slide_autofit,
        );
        paint(&mut ctx, table, 1);
        // Catches: the painted height of a table its text has grown never read back, so a click in its last rows lands
        // on the shape behind it (or on nothing) and the next typed letter is lost.
        assert!(
            ctx.layout_read_records
                .iter()
                .any(|r| r.text_extent.as_deref() == Some(table.id.as_str())),
            "no read of where the table is painted"
        );
        for label in ["1A", "1B", "1C", "2A", "2B", "2C", "3A", "3B", "3C"] {
            assert!(
                intern.0.iter().any(|s| s == label),
                "painted table missing {label}"
            );
        }
        assert!(
            intern.0.iter().any(|s| s == "#DAE3F3"),
            "cells missing pale blue fill"
        );
        assert!(intern.0.iter().any(|s| s == "33.33%"));
        assert!(intern.0.iter().any(|s| s == "66px"));
        assert!(intern.0.iter().any(|s| s == "colgroup"));
    }
}
