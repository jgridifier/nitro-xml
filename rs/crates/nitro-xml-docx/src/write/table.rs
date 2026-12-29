// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write-table.ts; changes listed in PROVENANCE.md.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use nitro_xml_opc::xml::{Element, Node};

use super::element::{
    children_w, first_w, first_w_mut, make_w, remove_w_children, replace_children_local, set_w_attr,
};
use super::paragraph::{create_paragraph, write_paragraph};
use super::table_props::{sync_cell, sync_row, sync_table};
use crate::body_blocks::{at_path_mut, kid_paths, kids};
use crate::table::can_edit_table_structure_with_spans;

fn table_layout(table: &Value) -> Vec<Vec<Vec<String>>> {
    let mut out = Vec::new();
    let empty: &[Value] = &[];
    let rows = table.get("rows").and_then(|r| r.as_array());
    for row in rows.map(|v| v.as_slice()).unwrap_or(empty) {
        let mut row_ids = Vec::new();
        for cell in row.as_array().map(|v| v.as_slice()).unwrap_or(empty) {
            let ids = cell
                .get("paragraphs")
                .and_then(|p| p.as_array())
                .map(|ps| {
                    ps.iter()
                        .filter_map(|p| p.get("id").and_then(|id| id.as_str()).map(String::from))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            row_ids.push(ids);
        }
        out.push(row_ids);
    }
    out
}

struct SourceCell {
    row: usize,
    col: usize,
    cell: Element,
    paragraphs: Vec<Value>,
}

/// Build a new `w:tbl` (grid + rows) for a table that was not in the open package.
pub fn create_table(table: &Value) -> Result<Element, String> {
    let cols = table
        .get("rows")
        .and_then(|r| r.as_array())
        .and_then(|rows| rows.first())
        .and_then(|row| row.as_array())
        .map(|cells| cells.iter().map(span_of).sum::<usize>())
        .unwrap_or(1)
        .max(1);
    let mut node = make_w("tbl");
    let mut grid = make_w("tblGrid");
    for _ in 0..cols {
        let mut col = make_w("gridCol");
        set_w_attr(&mut col, "w", "2400");
        grid.children.push(Node::Element(col));
    }
    node.children.push(Node::Element(grid));
    write_table(table, &node, None)
}

pub fn write_table(table: &Value, node: &Element, base: Option<&Value>) -> Result<Element, String> {
    let mut out = write_table_content(table, node, base)?;
    stamp_cell_para_ids(&mut out, table);
    Ok(out)
}

/// Rows, cells and cell paragraphs written back over the old ones, inside any content control that
/// holds them (#1390).
fn replace_kids(
    parent: &mut Element,
    local: &str,
    old_len: usize,
    outputs: &[Element],
) -> Result<(), String> {
    if !crate::body_blocks::has_block_wrappers(parent) {
        replace_children_local(parent, local, old_len, outputs);
        return Ok(());
    }
    if crate::body_blocks::replace_kids(parent, local, outputs) {
        Ok(())
    } else {
        Err("Cannot change the structure of a merged, nested, or complex table".into())
    }
}

/// Cell paragraphs keep their stable `paraId` (#698) even when the table or cell was copied
/// through unchanged. A row or cell whose shape does not match the model is left as written.
fn stamp_cell_para_ids(out: &mut Element, table: &Value) {
    let rows = table.get("rows").and_then(|r| r.as_array());
    let row_paths = kid_paths(out, "tr");
    for (row, row_path) in rows.into_iter().flatten().zip(&row_paths) {
        let cells = row.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let Some(tr) = at_path_mut(out, row_path) else {
            return;
        };
        let cell_paths = kid_paths(tr, "tc");
        if cell_paths.len() != cells.len() {
            continue;
        }
        for (cell, cell_path) in cells.iter().zip(&cell_paths) {
            let Some(tc) = at_path_mut(tr, cell_path) else {
                continue;
            };
            let paras = cell
                .get("paragraphs")
                .and_then(|p| p.as_array())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let paths = kid_paths(tc, "p");
            if paths.len() != paras.len() {
                continue;
            }
            for (para, path) in paras.iter().zip(&paths) {
                if let Some(p) = at_path_mut(tc, path) {
                    super::paragraph::stamp_para_id(p, para);
                }
            }
        }
    }
}

fn write_table_content(
    table: &Value,
    node: &Element,
    base: Option<&Value>,
) -> Result<Element, String> {
    let empty: &[Value] = &[];
    if base.is_some_and(|b| table == b) {
        return Ok(node.clone());
    }
    let structural = base.is_some_and(|b| table_layout(table) != table_layout(b));
    if structural && !can_edit_table_structure_with_spans(node) {
        return Err("Cannot change the structure of a merged, nested, or complex table".into());
    }

    let old_rows: Vec<Element> = kids(node, "tr").into_iter().cloned().collect();
    let mut source_by_id: HashMap<String, SourceCell> = HashMap::new();
    // Every paragraph of the table by id: one that a merge moved to another cell is still written from its own XML.
    let mut paragraph_by_id: HashMap<String, (Element, Value)> = HashMap::new();
    if let Some(base) = base {
        let base_rows = base.get("rows").and_then(|r| r.as_array());
        for (ri, row) in base_rows
            .map(|v| v.as_slice())
            .unwrap_or(empty)
            .iter()
            .enumerate()
        {
            for (ci, cell) in row
                .as_array()
                .map(|v| v.as_slice())
                .unwrap_or(empty)
                .iter()
                .enumerate()
            {
                let old_tc: Option<Element> = old_rows
                    .get(ri)
                    .and_then(|tr| kids(tr, "tc").get(ci).map(|cell| (*cell).clone()));
                let paras = cell
                    .get("paragraphs")
                    .and_then(|p| p.as_array())
                    .cloned()
                    .unwrap_or_default();
                let old_ps = old_tc.as_ref().map(|tc| kids(tc, "p")).unwrap_or_default();
                for (pi, p) in paras.iter().enumerate() {
                    if let Some(id) = p.get("id").and_then(|v| v.as_str()) {
                        if let Some(old) = old_ps.get(pi) {
                            paragraph_by_id.insert(id.to_owned(), ((*old).clone(), p.clone()));
                        }
                        if let Some(tc) = old_tc.clone() {
                            source_by_id.insert(
                                id.to_owned(),
                                SourceCell {
                                    row: ri,
                                    col: ci,
                                    cell: tc,
                                    paragraphs: paras.clone(),
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    let mut out = node.clone();
    let mut used_rows = HashSet::new();
    let mut next_rows: Vec<Element> = Vec::new();
    let rows = table
        .get("rows")
        .and_then(|r| r.as_array())
        .map(|v| v.as_slice())
        .unwrap_or(empty);

    for (row_index, row) in rows.iter().enumerate() {
        let cells = row.as_array().map(|v| v.as_slice()).unwrap_or(empty);
        if cells.is_empty() {
            return Err("Tables must contain rectangular rows".into());
        }
        let mut source_row: Option<usize> = None;
        for cell in cells {
            let id = cell
                .get("paragraphs")
                .and_then(|p| p.as_array())
                .and_then(|ps| ps.first())
                .and_then(|p| p.get("id"))
                .and_then(|id| id.as_str());
            if let Some(id) = id {
                if let Some(src) = source_by_id.get(id) {
                    if source_row.is_some() && source_row != Some(src.row) {
                        return Err("Moving paragraphs between table rows is not supported".into());
                    }
                    source_row = Some(src.row);
                }
            }
        }
        if let Some(sr) = source_row {
            if used_rows.contains(&sr) {
                return Err("Splitting an existing table row is not supported".into());
            }
            used_rows.insert(sr);
        }

        let tr = match source_row.and_then(|sr| old_rows.get(sr).cloned()) {
            Some(tr) => tr,
            None => new_row(cells, &source_by_id, &old_rows),
        };
        let old_cells: Vec<Element> = kids(&tr, "tc").into_iter().cloned().collect();
        let mut next_cells: Vec<Element> = Vec::new();

        for (ci, cell) in cells.iter().enumerate() {
            let paras = cell
                .get("paragraphs")
                .and_then(|p| p.as_array())
                .ok_or_else(|| format!("cell {row_index},{ci} missing paragraphs"))?;
            if paras.is_empty() {
                return Err("cell must have at least one paragraph".into());
            }
            let para_id = paras[0].get("id").and_then(|v| v.as_str());
            let source = para_id.and_then(|id| source_by_id.get(id));
            let tc = match source {
                Some(s) => s.cell.clone(),
                None => new_cell(cell, &source_by_id),
            };
            let old_paragraphs: Vec<Element> = kids(&tc, "p").into_iter().cloned().collect();
            // The cell this one was before the edit (a moved cell keeps its own baseline).
            let base_cell = source.and_then(|s| {
                base?
                    .get("rows")
                    .and_then(|r| r.as_array())
                    .and_then(|rows| rows.get(s.row))
                    .and_then(|r| r.as_array())
                    .and_then(|row| row.get(s.col))
            });
            if base_cell.is_some_and(|bc| bc == cell) {
                next_cells.push(tc);
                continue;
            }
            let base_paras = base_cell.and_then(|c| c.get("paragraphs").and_then(|p| p.as_array()));
            let mut next_paragraphs: Vec<Element> = Vec::new();
            for (pi, para) in paras.iter().enumerate() {
                let own = para
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| paragraph_by_id.get(id));
                let base_para = base_paras.and_then(|bp| bp.get(pi));
                let written = if let Some((old, was)) = own {
                    write_paragraph(para, old, Some(was))?
                } else if base.is_some() {
                    create_paragraph(para)?
                } else if let Some(old) = old_paragraphs.get(pi) {
                    write_paragraph(para, old, base_para)?
                } else {
                    create_paragraph(para)?
                };
                next_paragraphs.push(written);
            }
            let mut tc_mut = tc;
            // A new cell carries its template's properties, its own span and width.
            let template = cell
                .get("tcFrom")
                .and_then(Value::as_str)
                .and_then(|id| source_by_id.get(id))
                .and_then(|s| {
                    let mut was = base?.get("rows")?.get(s.row)?.get(s.col)?.clone();
                    was.as_object_mut()?.remove("verticalMerge");
                    Some(was)
                });
            sync_cell(&mut tc_mut, cell, base_cell.or(template.as_ref()));
            replace_kids(&mut tc_mut, "p", old_paragraphs.len(), &next_paragraphs)?;
            next_cells.push(tc_mut);
        }
        let mut tr_mut = tr;
        let row_props = |t: &Value, i: usize| t.get("rowProperties")?.get(i).cloned();
        sync_row(
            &mut tr_mut,
            row_props(table, row_index).as_ref(),
            source_row.and_then(|r| row_props(base?, r)).as_ref(),
        );
        replace_kids(&mut tr_mut, "tc", old_cells.len(), &next_cells)?;
        next_rows.push(tr_mut);
    }

    let old_row_count = kids(&out, "tr").len();
    replace_kids(&mut out, "tr", old_row_count, &next_rows)?;

    if structural {
        let width: usize = rows
            .first()
            .and_then(|r| r.as_array())
            .map(|cells| cells.iter().map(span_of).sum())
            .unwrap_or(0);
        let widths: Option<Vec<u64>> = table
            .get("grid")
            .and_then(|g| g.as_array())
            .filter(|g| g.len() == width)
            .and_then(|g| g.iter().map(|w| w.as_u64()).collect());
        if let Some(grid) = first_w(&out, "tblGrid").cloned() {
            let old_cols: Vec<Element> =
                children_w(&grid, "gridCol").into_iter().cloned().collect();
            let mut next_cols: Vec<Element> = Vec::new();
            for index in 0..width {
                let mut col = old_cols
                    .get(index)
                    .or_else(|| old_cols.last())
                    .cloned()
                    .unwrap_or_else(|| make_w("gridCol"));
                if let Some(w) = widths.as_ref().map(|w| w[index]) {
                    set_w_attr(&mut col, "w", &w.to_string());
                }
                next_cols.push(col);
            }
            if next_cols != old_cols {
                let mut grid_mut = grid;
                replace_children_local(&mut grid_mut, "gridCol", old_cols.len(), &next_cols);
                for child in &mut out.children {
                    if let nitro_xml_opc::xml::Node::Element(e) = child {
                        if e.local == "tblGrid" {
                            *e = grid_mut;
                            break;
                        }
                    }
                }
            }
        }
    }

    sync_table(&mut out, table, base);

    Ok(out)
}

fn span_of(cell: &Value) -> usize {
    cell.get("gridSpan")
        .and_then(|g| g.as_u64())
        .filter(|n| *n >= 1)
        .map_or(1, |n| n as usize)
}

/// A cell the package did not have: a bare `w:tc` carrying the properties of the cell it was
/// cloned from (`tcFrom`, the first paragraph id of that cell), with the span and width of the
/// model cell.
fn new_cell(cell: &Value, source_by_id: &HashMap<String, SourceCell>) -> Element {
    let mut tc = make_w("tc");
    let template = cell
        .get("tcFrom")
        .and_then(|v| v.as_str())
        .and_then(|id| source_by_id.get(id));
    let mut props = template
        .and_then(|t| first_w(&t.cell, "tcPr").cloned())
        .unwrap_or_else(|| make_w("tcPr"));
    remove_w_children(&mut props, "gridSpan");
    remove_w_children(&mut props, "vMerge");
    let span = span_of(cell);
    if span > 1 {
        let mut g = make_w("gridSpan");
        set_w_attr(&mut g, "val", &span.to_string());
        // tcW comes first, then gridSpan (CT_TcPrBase order).
        let at = props
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if e.local == "tcW"))
            .map_or(0, |i| i + 1);
        props.children.insert(at, Node::Element(g));
    }
    match cell.get("widthTwips").and_then(|w| w.as_u64()) {
        Some(w) => {
            if first_w(&props, "tcW").is_none() {
                props.children.insert(0, Node::Element(make_w("tcW")));
            }
            if let Some(t) = first_w_mut(&mut props, "tcW") {
                set_w_attr(t, "w", &w.to_string());
                set_w_attr(t, "type", "dxa");
            }
        }
        None => remove_w_children(&mut props, "tcW"),
    }
    if !props.children.is_empty() {
        tc.children.push(Node::Element(props));
    }
    tc
}

/// A row the package did not have: a bare `w:tr` with the `w:trPr` of the row its first cell was
/// cloned from, minus the repeat-as-header flag.
fn new_row(
    cells: &[Value],
    source_by_id: &HashMap<String, SourceCell>,
    old_rows: &[Element],
) -> Element {
    let mut tr = make_w("tr");
    let template_row = cells
        .first()
        .and_then(|c| c.get("tcFrom"))
        .and_then(|v| v.as_str())
        .and_then(|id| source_by_id.get(id))
        .and_then(|t| old_rows.get(t.row));
    if let Some(mut props) = template_row.and_then(|r| first_w(r, "trPr").cloned()) {
        remove_w_children(&mut props, "tblHeader");
        if !props.children.is_empty() {
            tr.children.push(Node::Element(props));
        }
    }
    tr
}
