// SPDX-License-Identifier: MIT
//! Word-style table edits at a cell: insert / delete a row or column, delete the table.
//!
//! Unlike the parity-tested `insertTableRow` family in [`super::table`], these address a cell,
//! respect `gridSpan`, keep `grid` / cell widths consistent, and clone the formatting of the
//! neighbouring row or column (`tcFrom`, resolved by the writer). Where a merge makes the result
//! ambiguous they refuse with a stable code instead of guessing:
//!
//! - `table_merge_ambiguous`: a vertical merge is present, a horizontal merge crosses the column
//!   boundary, or the column to delete is part of a merged cell.
//! - `table_structure_locked`: the package table has content the writer cannot rebuild safely
//!   (nested tables, `gridBefore`, tracked table changes, ...).
//! - `table_last_row` / `table_last_column`: deleting it would leave an empty table (use delete
//!   table).
//! - `table_cell_not_found`: the address is not a cell of that table.

use std::any::Any;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Map, Value};

use super::host::DocxHost;

/// Codes this module refuses with (the loader and tests branch on them).
pub const TABLE_REFUSAL_CODES: &[&str] = &[
    "table_merge_ambiguous",
    "table_structure_locked",
    "table_last_row",
    "table_last_column",
    "table_cell_not_found",
    "table_cell_paragraph_unsupported",
];

fn other(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

fn rows_of(table: &Value) -> &[Value] {
    table
        .get("rows")
        .and_then(|r| r.as_array())
        .map_or(&[], Vec::as_slice)
}

fn cells_of(row: &Value) -> &[Value] {
    row.as_array().map_or(&[], Vec::as_slice)
}

fn span_of(cell: &Value) -> usize {
    cell.get("gridSpan")
        .and_then(|g| g.as_u64())
        .filter(|n| *n >= 1)
        .map_or(1, |n| n as usize)
}

/// Grid column each cell of `row` starts at.
fn starts(row: &Value) -> Vec<usize> {
    let mut at = 0;
    cells_of(row)
        .iter()
        .map(|c| {
            let s = at;
            at += span_of(c);
            s
        })
        .collect()
}

fn total_columns(row: &Value) -> usize {
    cells_of(row).iter().map(span_of).sum()
}

fn first_para_id(cell: &Value) -> Option<&str> {
    cell.get("paragraphs")?.get(0)?.get("id")?.as_str()
}

/// Id of the package cell `cell` formats like: its own `tcFrom`, else its first paragraph.
fn clone_source(cell: &Value) -> Option<String> {
    cell.get("tcFrom")
        .and_then(|v| v.as_str())
        .or_else(|| first_para_id(cell))
        .map(str::to_owned)
}

fn fresh_id(host: &DocxHost, table: &Value, seed: &str) -> String {
    let taken = |id: &str| {
        host.find_cell_paragraph(id).is_some()
            || host
                .blocks
                .iter()
                .any(|b| b.get("id").and_then(|v| v.as_str()) == Some(id))
    };
    let base = table.get("id").and_then(|v| v.as_str()).unwrap_or("tbl");
    let mut n = 1usize;
    loop {
        let id = format!("{base}-{seed}n{n}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

/// An empty paragraph that keeps the paragraph and run formatting of `template`.
fn blank_paragraph(id: String, template: Option<&Value>) -> Value {
    let mut para = Map::new();
    let mut run = Map::new();
    if let Some(t) = template.and_then(|t| t.as_object()) {
        for (k, v) in t {
            if matches!(k.as_str(), "id" | "runs" | "markRevision" | "type") || v.is_array() {
                continue;
            }
            para.insert(k.clone(), v.clone());
        }
        let first = t
            .get("runs")
            .and_then(|r| r.get(0))
            .and_then(|r| r.as_object());
        for (k, v) in first.into_iter().flatten() {
            if matches!(
                k.as_str(),
                "text"
                    | "revision"
                    | "formatRevision"
                    | "break"
                    | "fieldChar"
                    | "fieldCode"
                    | "fieldFlags"
                    | "noteMark"
                    | "noteReference"
                    | "token"
            ) || v.is_array()
            {
                continue;
            }
            run.insert(k.clone(), v.clone());
        }
    }
    run.insert("text".into(), json!(""));
    para.insert("type".into(), json!("paragraph"));
    para.insert("id".into(), json!(id));
    para.insert("runs".into(), json!([Value::Object(run)]));
    Value::Object(para)
}

/// A new cell shaped like `template` (span, width) with one blank paragraph.
fn blank_cell(host: &DocxHost, table: &Value, template: &Value, span: usize, seed: &str) -> Value {
    let id = fresh_id(host, table, seed);
    let tpl_para = template
        .get("paragraphs")
        .and_then(|p| p.get(0))
        .filter(|p| p.is_object());
    let mut cell = Map::new();
    cell.insert("paragraphs".into(), json!([blank_paragraph(id, tpl_para)]));
    if span > 1 {
        cell.insert("gridSpan".into(), json!(span));
    }
    if let Some(w) = template.get("widthTwips") {
        cell.insert("widthTwips".into(), w.clone());
    }
    if let Some(src) = clone_source(template) {
        cell.insert("tcFrom".into(), json!(src));
    }
    Value::Object(cell)
}

/// Checks shared by every structural op; returns the table block's rectangular shape.
fn check_table(host: &mut DocxHost, block: usize) -> Result<(), EditError> {
    host.ensure_base_blocks();
    let table = host.table_mut(block).map_err(other)?.clone();
    let mut width = None;
    for row in rows_of(&table) {
        for cell in cells_of(row) {
            if cell.get("verticalMerge").is_some() {
                return Err(EditError::refused(
                    "table_merge_ambiguous",
                    "The table has vertically merged cells; rows and columns cannot be changed without guessing which cells to merge",
                ));
            }
            if cell.get("nestedTables").is_some() {
                return Err(EditError::refused(
                    "table_structure_locked",
                    "The table contains a nested table; its rows and columns cannot be changed here",
                ));
            }
        }
        let w = total_columns(row);
        if *width.get_or_insert(w) != w {
            return Err(EditError::refused(
                "table_structure_locked",
                "The table rows do not cover the same grid columns",
            ));
        }
    }
    if !crate::write::table_structure_editable(host, block) {
        return Err(EditError::refused(
            "table_structure_locked",
            "The table has content (merged, nested or tracked rows) whose structure cannot be changed here without losing it",
        ));
    }
    Ok(())
}

fn table_mut(host: &mut DocxHost, block: usize) -> Result<&mut Map<String, Value>, EditError> {
    host.table_mut(block)
        .map_err(other)?
        .as_object_mut()
        .ok_or_else(|| other("table is not an object"))
}

fn rows_mut(table: &mut Map<String, Value>) -> Result<&mut Vec<Value>, EditError> {
    table
        .get_mut("rows")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| other("table missing rows"))
}

fn cell_not_found(row: usize, col: usize) -> EditError {
    EditError::refused(
        "table_cell_not_found",
        format!("No table cell at row {row}, column {col}"),
    )
}

/// Insert a blank row above (`below == false`) or below `row`, shaped like it (spans, widths,
/// cell and paragraph formatting). Returns the new row's index.
pub fn insert_row(
    host: &mut DocxHost,
    block: usize,
    row: usize,
    below: bool,
) -> Result<usize, EditError> {
    check_table(host, block)?;
    let table = host.table_mut(block).map_err(other)?.clone();
    let template = rows_of(&table)
        .get(row)
        .ok_or_else(|| cell_not_found(row, 0))?
        .clone();
    let cells: Vec<Value> = cells_of(&template)
        .iter()
        .enumerate()
        .map(|(c, tpl)| blank_cell(host, &table, tpl, span_of(tpl), &format!("r{row}c{c}")))
        .collect();
    let at = if below { row + 1 } else { row };
    let t = table_mut(host, block)?;
    rows_mut(t)?.insert(at, Value::Array(cells));
    if let Some(props) = t.get_mut("rowProperties").and_then(|p| p.as_array_mut()) {
        let mut copy = props.get(row).cloned().unwrap_or_else(|| json!({}));
        if let Some(o) = copy.as_object_mut() {
            o.remove("header");
        }
        props.insert(at.min(props.len()), copy);
    }
    host.mark_touched(block);
    Ok(at)
}

/// Delete `row`. The last remaining row cannot be deleted (delete the table instead).
pub fn delete_row(host: &mut DocxHost, block: usize, row: usize) -> Result<(), EditError> {
    check_table(host, block)?;
    let len = rows_of(host.table_mut(block).map_err(other)?).len();
    if row >= len {
        return Err(cell_not_found(row, 0));
    }
    if len == 1 {
        return Err(EditError::refused(
            "table_last_row",
            "Cannot delete the only row of a table; delete the table instead",
        ));
    }
    let t = table_mut(host, block)?;
    rows_mut(t)?.remove(row);
    if let Some(props) = t.get_mut("rowProperties").and_then(|p| p.as_array_mut()) {
        if row < props.len() {
            props.remove(row);
        }
    }
    host.mark_touched(block);
    Ok(())
}

/// Grid column the cell at (`row`, `col`) starts at, and its span.
fn locate(table: &Value, row: usize, col: usize) -> Result<(usize, usize), EditError> {
    let r = rows_of(table)
        .get(row)
        .ok_or_else(|| cell_not_found(row, col))?;
    let cell = cells_of(r)
        .get(col)
        .ok_or_else(|| cell_not_found(row, col))?;
    Ok((starts(r)[col], span_of(cell)))
}

fn grid_widths(table: &Value) -> Option<Vec<u64>> {
    let total = rows_of(table).first().map(total_columns)?;
    let g: Vec<u64> = table
        .get("grid")?
        .as_array()?
        .iter()
        .filter_map(|w| w.as_u64())
        .collect();
    (g.len() == total).then_some(g)
}

/// Insert a blank column left of (`right == false`) or right of the cell at (`row`, `col`).
/// Every row must have a cell edge at that grid line, else the merge decides and we refuse.
/// The neighbouring column gives up half its width, so the table keeps its width.
pub fn insert_column(
    host: &mut DocxHost,
    block: usize,
    row: usize,
    col: usize,
    right: bool,
) -> Result<(), EditError> {
    check_table(host, block)?;
    let table = host.table_mut(block).map_err(other)?.clone();
    let (start, span) = locate(&table, row, col)?;
    let line = if right { start + span } else { start };
    let total = rows_of(&table).first().map_or(0, total_columns);
    // Per row: the cell index to insert before, and the cell just left of the line (the one whose
    // formatting is cloned; the first cell when inserting at the left edge).
    let mut plan = Vec::new();
    for (ri, r) in rows_of(&table).iter().enumerate() {
        let st = starts(r);
        let at = if line == total {
            st.len()
        } else {
            st.iter().position(|s| *s == line).ok_or_else(|| {
                EditError::refused(
                    "table_merge_ambiguous",
                    format!("A merged cell in row {ri} crosses the new column, so it is unclear whether to widen it or add a cell"),
                )
            })?
        };
        plan.push(at);
    }
    // Width bookkeeping: the donor grid column is the one left of the line (or the first one).
    let donor = line.saturating_sub(1).min(total.saturating_sub(1));
    let widths = grid_widths(&table);
    let new_w = widths.as_ref().map(|g| g[donor] / 2);
    let mut new_cells = Vec::new();
    for (ri, r) in rows_of(&table).iter().enumerate() {
        let cells = cells_of(r);
        let at = plan[ri];
        let tpl = &cells[at.saturating_sub(1).min(cells.len() - 1)];
        let mut cell = blank_cell(host, &table, tpl, 1, &format!("r{ri}c{at}"));
        match new_w {
            Some(w) if tpl.get("widthTwips").is_some() => cell["widthTwips"] = json!(w),
            _ => {
                if let Some(o) = cell.as_object_mut() {
                    o.remove("widthTwips");
                }
            }
        }
        new_cells.push(cell);
    }
    let t = table_mut(host, block)?;
    for (ri, row_v) in rows_mut(t)?.iter_mut().enumerate() {
        let cells = row_v
            .as_array_mut()
            .ok_or_else(|| other(format!("row {ri} is not an array")))?;
        if let Some(w) = new_w {
            // The cell covering the donor column gives up the width the new cell takes.
            let mut at = 0;
            for c in cells.iter_mut() {
                let s = span_of(c);
                if at <= donor && donor < at + s {
                    if let Some(cw) = c.get("widthTwips").and_then(|x| x.as_u64()) {
                        c["widthTwips"] = json!(cw.saturating_sub(w));
                    }
                }
                at += s;
            }
        }
        cells.insert(plan[ri], new_cells[ri].clone());
    }
    if let (Some(w), Some(mut g)) = (new_w, widths) {
        g[donor] = g[donor].saturating_sub(w);
        g.insert(line, w);
        t.insert("grid".into(), json!(g));
    }
    host.mark_touched(block);
    Ok(())
}

/// Delete the column of the cell at (`row`, `col`). Refuses when that cell, or the cell it sits
/// over in another row, is merged across columns. Its width goes to the neighbouring column.
pub fn delete_column(
    host: &mut DocxHost,
    block: usize,
    row: usize,
    col: usize,
) -> Result<(), EditError> {
    check_table(host, block)?;
    let table = host.table_mut(block).map_err(other)?.clone();
    let (start, span) = locate(&table, row, col)?;
    let total = rows_of(&table).first().map_or(0, total_columns);
    if total <= 1 {
        return Err(EditError::refused(
            "table_last_column",
            "Cannot delete the only column of a table; delete the table instead",
        ));
    }
    if span != 1 {
        return Err(EditError::refused(
            "table_merge_ambiguous",
            "The cell is merged across columns, so it is unclear which column to delete",
        ));
    }
    let mut at = Vec::new();
    for (ri, r) in rows_of(&table).iter().enumerate() {
        let st = starts(r);
        match st.iter().position(|s| *s == start) {
            Some(i) if span_of(&cells_of(r)[i]) == 1 => at.push(i),
            _ => {
                return Err(EditError::refused(
                    "table_merge_ambiguous",
                    format!(
                    "A merged cell in row {ri} covers the column, so it is unclear what to delete"
                ),
                ))
            }
        }
    }
    let widths = grid_widths(&table);
    let receiver = if start > 0 { start - 1 } else { 1 };
    let freed = widths.as_ref().map(|g| g[start]);
    let t = table_mut(host, block)?;
    for (ri, row_v) in rows_mut(t)?.iter_mut().enumerate() {
        let cells = row_v
            .as_array_mut()
            .ok_or_else(|| other(format!("row {ri} is not an array")))?;
        if let Some(w) = freed {
            let mut pos = 0;
            for c in cells.iter_mut() {
                let s = span_of(c);
                if pos <= receiver && receiver < pos + s {
                    if let Some(cw) = c.get("widthTwips").and_then(|x| x.as_u64()) {
                        c["widthTwips"] = json!(cw + w);
                    }
                }
                pos += s;
            }
        }
        cells.remove(at[ri]);
    }
    if let (Some(w), Some(mut g)) = (freed, widths) {
        g[receiver] += w;
        g.remove(start);
        t.insert("grid".into(), json!(g));
    }
    host.mark_touched(block);
    Ok(())
}

/// Remove the whole table block (and the cell paragraphs it held).
pub fn delete_table(host: &mut DocxHost, block: usize) -> Result<(), EditError> {
    host.table_mut(block).map_err(other)?;
    super::table::delete_table(host, block)
}

fn host_mut(host: &mut dyn Any) -> Result<&mut DocxHost, EditError> {
    host.downcast_mut::<DocxHost>()
        .ok_or_else(|| other("expected DocxHost"))
}

fn usize_arg(args: &Value, key: &str) -> Result<usize, EditError> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .ok_or_else(|| other(format!("missing {key}")))
}

fn change(label: String) -> ChangeSet {
    let mut cs = ChangeSet::new(ChangeKind::Structure, label);
    cs.structural = true;
    cs.dirty_parts = vec!["word/document.xml".into()];
    cs
}

/// `tableInsertRow`, `tableDeleteRow`, `tableInsertColumn`, `tableDeleteColumn`, `tableDelete`.
/// Args: `blockIndex` (the table block), `row`, `col` (cell index in its row), `below` / `right`.
pub fn register_table_op_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("tableInsertRow", "tableInsertRow").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (bi, row) = (usize_arg(args, "blockIndex")?, usize_arg(args, "row")?);
            let below = args.get("below").and_then(|v| v.as_bool()).unwrap_or(true);
            insert_row(h, bi, row, below)?;
            Ok(change(format!("tableInsertRow {bi},{row}")))
        }),
    );
    registry.register(
        Command::stub("tableDeleteRow", "tableDeleteRow").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (bi, row) = (usize_arg(args, "blockIndex")?, usize_arg(args, "row")?);
            delete_row(h, bi, row)?;
            Ok(change(format!("tableDeleteRow {bi},{row}")))
        }),
    );
    registry.register(
        Command::stub("tableInsertColumn", "tableInsertColumn").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (bi, row, col) = (
                usize_arg(args, "blockIndex")?,
                usize_arg(args, "row")?,
                usize_arg(args, "col")?,
            );
            let right = args.get("right").and_then(|v| v.as_bool()).unwrap_or(true);
            insert_column(h, bi, row, col, right)?;
            Ok(change(format!("tableInsertColumn {bi},{row},{col}")))
        }),
    );
    registry.register(
        Command::stub("tableDeleteColumn", "tableDeleteColumn").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (bi, row, col) = (
                usize_arg(args, "blockIndex")?,
                usize_arg(args, "row")?,
                usize_arg(args, "col")?,
            );
            delete_column(h, bi, row, col)?;
            Ok(change(format!("tableDeleteColumn {bi},{row},{col}")))
        }),
    );
    registry.register(
        Command::stub("tableDelete", "tableDelete").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = usize_arg(args, "blockIndex")?;
            delete_table(h, bi)?;
            Ok(change(format!("tableDelete {bi}")))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::text::insert_text;
    use crate::editor::DocxEditor;
    use crate::write::save_docx;
    use crate::xml_util::ElementExt;
    use nitro_xml_opc::opc::Package;
    use nitro_xml_opc::write::PackageWriter;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn cell(text: &str, w: u32, extra: &str) -> String {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{w}" w:type="dxa"/>{extra}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    }

    /// A docx whose body is `body` (one small real package, document.xml swapped).
    fn docx(body: &str) -> Vec<u8> {
        let base = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>before</w:t></w:r></w:p>{body}<w:p><w:r><w:t>after</w:t></w:r></w:p></w:body></w:document>"#
        );
        let mut w = PackageWriter::open(base.as_slice()).expect("open base");
        w.add_text("word/document.xml", xml, None);
        w.finish().expect("finish")
    }

    /// 2x2 table, header row shaded, widths 3000 / 5000.
    fn plain() -> Vec<u8> {
        docx(&format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="5000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
            cell(
                "A",
                3000,
                r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#
            ),
            cell(
                "B",
                5000,
                r#"<w:shd w:val="clear" w:color="auto" w:fill="D9D9D9"/>"#
            ),
            cell("C", 3000, ""),
            cell("D", 5000, ""),
        ))
    }

    /// Row 0: one cell spanning both columns; row 1: two cells.
    fn spanned() -> Vec<u8> {
        docx(&format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="5000"/></w:tblGrid><w:tr>{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
            cell("Title", 8000, r#"<w:gridSpan w:val="2"/>"#),
            cell("C", 3000, ""),
            cell("D", 5000, ""),
        ))
    }

    fn vmerged() -> Vec<u8> {
        docx(&format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="5000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
            cell("A", 3000, r#"<w:vMerge w:val="restart"/>"#),
            cell("B", 5000, ""),
            cell("", 3000, "<w:vMerge/>"),
            cell("D", 5000, ""),
        ))
    }

    fn table_block(host: &DocxHost) -> usize {
        host.blocks
            .iter()
            .position(|b| b["type"] == "table")
            .expect("table")
    }

    fn cell_text(host: &DocxHost, r: usize, c: usize) -> String {
        let t = &host.blocks[table_block(host)];
        t["rows"][r][c]["paragraphs"][0]["runs"]
            .as_array()
            .map(|rs| {
                rs.iter()
                    .map(|x| x["text"].as_str().unwrap_or(""))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Save, reopen, and check what Word needs of every `w:tbl`: grid columns equal the row
    /// width (sum of spans), `tcPr` leads each `tc`, and each `tc` ends with a `w:p`.
    fn save_and_check(host: &DocxHost, original: &[u8]) -> (DocxHost, String) {
        let saved = save_docx(host, original).expect("save");
        let mut pkg = Package::open(&saved).expect("reopen package");
        let xml = pkg
            .text("word/document.xml")
            .expect("read")
            .expect("document.xml")
            .to_string();
        let doc = nitro_xml_opc::xml::parse_xml_str(&xml).expect("document.xml is well-formed");
        fn walk(e: &nitro_xml_opc::xml::Element, f: &mut dyn FnMut(&nitro_xml_opc::xml::Element)) {
            f(e);
            for c in e.element_children() {
                walk(c, f);
            }
        }
        let mut tables = 0;
        walk(&doc.root, &mut |e| {
            if e.local != "tbl" {
                return;
            }
            tables += 1;
            let kids =
                |p: &nitro_xml_opc::xml::Element, n: &str| -> Vec<nitro_xml_opc::xml::Element> {
                    p.element_children()
                        .into_iter()
                        .filter(|c| c.local == n)
                        .cloned()
                        .collect()
                };
            let grid = kids(e, "tblGrid");
            let cols = kids(&grid[0], "gridCol").len();
            for tr in kids(e, "tr") {
                let mut width = 0;
                for tc in kids(&tr, "tc") {
                    let span = kids(&tc, "tcPr")
                        .first()
                        .and_then(|p| kids(p, "gridSpan").first().cloned())
                        .and_then(|g| {
                            g.attrs
                                .iter()
                                .find(|a| a.local == "val")
                                .map(|a| a.value.clone())
                        })
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(1);
                    width += span;
                    let order: Vec<&str> = tc
                        .element_children()
                        .iter()
                        .map(|c| c.local.as_str())
                        .collect();
                    assert_eq!(order.last(), Some(&"p"), "tc must end with w:p: {order:?}");
                    if let Some(i) = order.iter().position(|n| *n == "tcPr") {
                        assert_eq!(i, 0, "tcPr must lead the tc: {order:?}");
                    }
                }
                assert_eq!(width, cols, "row width must equal tblGrid columns");
            }
        });
        assert!(tables > 0, "no table saved");
        (DocxHost::open(&saved).expect("reopen"), xml)
    }

    #[test]
    fn catches_cell_click_target_not_addressable_so_typing_missed_the_cell() {
        // Catches: #522, a table cell paragraph had no block index, so a caret in a cell fell back to the previous paragraph and typing never reached the cell.
        let bytes = plain();
        let mut host = DocxHost::open(&bytes).expect("open");
        let id = host.blocks[table_block(&host)]["rows"][0][1]["paragraphs"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let path = host
            .find_cell_paragraph(&id)
            .expect("cell paragraph found by id");
        let idx = host.cell_index(path).expect("cell paragraph has an index");
        assert!(
            idx >= host.blocks.len(),
            "cell paragraphs follow the top-level blocks"
        );
        insert_text(&mut host, idx, 1, "ZZ").expect("insert into cell");
        let (again, _) = save_and_check(&host, &bytes);
        assert_eq!(cell_text(&again, 0, 1), "BZZ");
        assert_eq!(cell_text(&again, 0, 0), "A");
    }

    #[test]
    fn catches_inserted_row_losing_the_row_formatting_or_breaking_the_grid() {
        // Catches: an inserted row written without the neighbour's cell formatting, or with a different cell count than tblGrid.
        let bytes = plain();
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        let at = insert_row(&mut host, b, 0, true).expect("insert row below header");
        assert_eq!(at, 1);
        let (again, xml) = save_and_check(&host, &bytes);
        let rows = again.blocks[b]["rows"].as_array().unwrap().len();
        assert_eq!(rows, 3);
        assert_eq!(cell_text(&again, 1, 0), "");
        assert_eq!(cell_text(&again, 2, 0), "C");
        assert_eq!(
            xml.matches("D9D9D9").count(),
            4,
            "the new row clones the header shading"
        );
    }

    #[test]
    fn catches_inserted_column_changing_table_width_or_leaving_stale_grid() {
        // Catches: insert column adding a w:gridCol without a width, or widening the table past its tblW.
        let bytes = plain();
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        insert_column(&mut host, b, 1, 0, true).expect("insert right of column 0");
        let (again, xml) = save_and_check(&host, &bytes);
        assert_eq!(again.blocks[b]["rows"][0].as_array().unwrap().len(), 3);
        assert_eq!(cell_text(&again, 0, 0), "A");
        assert_eq!(cell_text(&again, 0, 1), "");
        assert_eq!(cell_text(&again, 0, 2), "B");
        assert_eq!(
            again.blocks[b]["grid"],
            serde_json::json!([1500, 1500, 5000])
        );
        assert!(xml.contains(r#"w:w="1500""#));
        delete_column(&mut host, b, 0, 1).expect("delete the new column");
        let (back, _) = save_and_check(&host, &bytes);
        assert_eq!(back.blocks[b]["grid"], serde_json::json!([3000, 5000]));
        assert_eq!(cell_text(&back, 1, 1), "D");
    }

    #[test]
    fn catches_row_and_column_edits_in_a_gridspan_table_breaking_the_span_or_guessing() {
        // Catches: structure edits in a horizontally merged table losing the span, or splitting a merged cell instead of refusing.
        let bytes = spanned();
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        // A row copied from the merged title row keeps its span.
        insert_row(&mut host, b, 0, true).expect("row below the merged row");
        let (again, xml) = save_and_check(&host, &bytes);
        assert_eq!(again.blocks[b]["rows"][1].as_array().unwrap().len(), 1);
        assert_eq!(xml.matches(r#"w:val="2""#).count(), 2);
        // A column between the two columns would cut the merged cell: refused, nothing changed.
        let before = host.blocks.clone();
        let err = insert_column(&mut host, b, 2, 0, true).unwrap_err();
        assert_eq!(err.kind(), "table_merge_ambiguous", "{err}");
        let err = delete_column(&mut host, b, 2, 0).unwrap_err();
        assert_eq!(err.kind(), "table_merge_ambiguous", "{err}");
        assert_eq!(
            host.blocks, before,
            "a refused edit must not change the model"
        );
        // At the right edge every row has a boundary, so it is unambiguous.
        insert_column(&mut host, b, 2, 1, true).expect("column at the right edge");
        let (wide, _) = save_and_check(&host, &bytes);
        assert_eq!(wide.blocks[b]["rows"][2].as_array().unwrap().len(), 3);
        assert_eq!(wide.blocks[b]["rows"][0].as_array().unwrap().len(), 2);
    }

    #[test]
    fn catches_vertical_merge_being_edited_instead_of_refused() {
        // Catches: inserting a row through a vMerge chain, which would orphan the continue cell.
        let bytes = vmerged();
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        let before = host.blocks.clone();
        for err in [
            insert_row(&mut host, b, 0, true).unwrap_err(),
            delete_row(&mut host, b, 1).unwrap_err(),
            insert_column(&mut host, b, 0, 1, true).unwrap_err(),
            delete_column(&mut host, b, 0, 1).unwrap_err(),
        ] {
            assert_eq!(err.kind(), "table_merge_ambiguous", "{err}");
        }
        assert_eq!(host.blocks, before);
    }

    #[test]
    fn catches_last_row_or_column_delete_emptying_the_table() {
        // Catches: deleting the only row or column leaving a w:tbl with no cells (invalid OOXML).
        let bytes = docx(&format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr>{}</w:tr></w:tbl>"#,
            cell("only", 4000, "")
        ));
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        assert_eq!(
            delete_row(&mut host, b, 0).unwrap_err().kind(),
            "table_last_row"
        );
        assert_eq!(
            delete_column(&mut host, b, 0, 0).unwrap_err().kind(),
            "table_last_column"
        );
    }

    #[test]
    fn catches_table_edit_taking_more_than_one_undo_step() {
        // Catches: a table command split over several history entries, or undo leaving the new row behind.
        let bytes = plain();
        let mut ed = DocxEditor::open(&bytes).expect("open");
        let b = table_block(&ed.session.host);
        let before = ed.session.host.blocks.clone();
        ed.dispatch_command(
            "tableInsertRow",
            &serde_json::json!({ "blockIndex": b, "row": 1, "below": true }),
        )
        .expect("insert row");
        ed.dispatch_command(
            "tableInsertColumn",
            &serde_json::json!({ "blockIndex": b, "row": 0, "col": 0, "right": false }),
        )
        .expect("insert column");
        ed.dispatch_command(
            "tableDeleteRow",
            &serde_json::json!({ "blockIndex": b, "row": 0 }),
        )
        .expect("delete row");
        assert_eq!(
            ed.session.host.blocks[b]["rows"].as_array().unwrap().len(),
            2
        );
        ed.session.undo().expect("undo delete row");
        assert_eq!(
            ed.session.host.blocks[b]["rows"].as_array().unwrap().len(),
            3
        );
        ed.session.undo().expect("undo insert column");
        ed.session.undo().expect("undo insert row");
        assert_eq!(ed.session.host.blocks, before);
        ed.session.redo().expect("redo");
        assert_eq!(
            ed.session.host.blocks[b]["rows"].as_array().unwrap().len(),
            3
        );
    }

    #[test]
    fn catches_delete_table_leaving_cell_paragraphs_addressable() {
        // Catches: deleting a table but keeping its w:tbl in the saved body.
        let bytes = plain();
        let mut host = DocxHost::open(&bytes).expect("open");
        let b = table_block(&host);
        delete_table(&mut host, b).expect("delete table");
        let saved = save_docx(&host, &bytes).expect("save");
        let mut pkg = Package::open(&saved).expect("pkg");
        let xml = pkg.text("word/document.xml").unwrap().unwrap().to_string();
        assert!(!xml.contains("<w:tbl>") && xml.contains("before") && xml.contains("after"));
    }
}
