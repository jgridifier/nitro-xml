// SPDX-License-Identifier: MIT
//! Table Layout's Merge Cells, Split Cells and cell alignments, and the grid columns' `a16:colId`: what each does to the
//! model, to the saved `a:tbl`, and to the undo history.
use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::table::{CellAnchor, TableModel};
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::save_pptx;
use serde_json::{json, Value};

/// Two columns with `a16:colId` 20000 and 20001, six rows with `a16:rowId`, text in every cell.
const IDS: &[u8] =
    include_bytes!("../../../../fixtures/upstream/pptx/e0dce36d2088_table-paragraph-layout.pptx");
/// A 2 x 2 table whose grid columns carry no identity.
const PLAIN: &[u8] = include_bytes!("../../../../fixtures/agent-generated/pptxgenjs.pptx");

fn open(deck: &[u8]) -> (PptxEditor, String) {
    let mut ed = PptxEditor::open(deck).expect("open");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("the deck has a table")
        .id
        .clone();
    ed.select_elements([id.clone()]);
    (ed, id)
}

fn table(ed: &PptxEditor, id: &str) -> TableModel {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.table.clone())
        .expect("table")
}

/// What a table holds, cell by cell. A table restored from an undo snapshot spells a one-cell span as 0, so spans compare
/// as at least 1.
type Shape = (
    Vec<Option<usize>>,
    Vec<Vec<(String, u32, u32, bool, bool, Option<CellAnchor>)>>,
);

fn shape(ed: &PptxEditor, id: &str) -> Shape {
    let t = table(ed, id);
    let cells = t
        .rows
        .iter()
        .map(|r| {
            r.cells
                .iter()
                .map(|c| {
                    (
                        c.text.clone(),
                        c.grid_span.max(1),
                        c.row_span.max(1),
                        c.h_merge,
                        c.v_merge,
                        c.anchor,
                    )
                })
                .collect()
        })
        .collect();
    (t.columns.iter().map(|c| c.source_col).collect(), cells)
}

fn slide_xml(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("text")
        .expect("slide part")
        .to_owned()
}

fn save(ed: &PptxEditor, deck: &[u8]) -> Vec<u8> {
    save_pptx(&ed.session.host, deck).expect("save")
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

fn range(r0: u32, c0: u32, r1: u32, c1: u32) -> Value {
    json!({ "fromRow": r0, "fromCol": c0, "toRow": r1, "toCol": c1 })
}

/// The edit was refused with `want`, directly or through the history's rollback of the edit that ran.
fn refused_with(r: Result<(), EditError>, want: &str) {
    match r {
        Err(EditError::Refused { code, .. }) => assert_eq!(code, want),
        Err(EditError::Rollback {
            code: Some(code), ..
        }) => assert_eq!(code, want),
        other => panic!("expected {want}, got {other:?}"),
    }
}

/// The `val` of every `<tag ... val="N">` in the slide, in document order.
fn ext_ids(xml: &str, tag: &str) -> Vec<u32> {
    xml.split(&format!("<{tag}"))
        .skip(1)
        .map(|rest| {
            let val = rest.split("val=\"").nth(1).expect("a val");
            val.split('"').next().unwrap().parse().expect("a u32 id")
        })
        .collect()
}

#[test]
fn catches_merge_written_without_the_span_and_merge_flags_powerpoint_writes() {
    // Catches: Merge Cells writing only `gridSpan` (or only the anchor's spans) so PowerPoint reads the covered cells as
    // live cells and repairs the file; the covered cells' text staying in them; the anchor losing its text, or the
    // untouched cell properties (borders, margins) of the cells it merges being rewritten.
    let (mut ed, id) = open(IDS);
    let before = table(&ed, &id);
    let texts: Vec<String> = [(1, 0), (1, 1), (2, 0), (2, 1)]
        .iter()
        .map(|&(r, c)| before.rows[r].cells[c].text.clone())
        .collect();
    assert!(
        texts.iter().all(|t| !t.is_empty()),
        "the fixture's cells are not all filled: {texts:?}"
    );
    let opened = slide_xml(IDS);
    ed.dispatch_command("tablelayout.merge", &range(1, 0, 2, 1))
        .expect("merge");
    let t = table(&ed, &id);
    let anchor = &t.rows[1].cells[0];
    assert_eq!((anchor.grid_span, anchor.row_span), (2, 2));
    assert_eq!(
        anchor.text,
        texts.join("\n"),
        "the covered cells' text did not follow the anchor's, in reading order"
    );
    for (r, c, h, v) in [(1, 1, true, false), (2, 0, false, true), (2, 1, true, true)] {
        let cell = &t.rows[r].cells[c];
        assert_eq!((cell.h_merge, cell.v_merge), (h, v), "cell {r},{c} flags");
        assert_eq!(cell.text, "", "cell {r},{c} kept its text");
    }
    let saved = save(&ed, IDS);
    let xml = slide_xml(&saved);
    assert_eq!(count(&xml, r#"gridSpan="2""#), 1);
    assert_eq!(count(&xml, r#"rowSpan="2""#), 1);
    assert_eq!(count(&xml, r#"hMerge="1""#), 2, "cells (1,1) and (2,1)");
    assert_eq!(count(&xml, r#"vMerge="1""#), 2, "cells (2,0) and (2,1)");
    for kept in ["<a:lnL ", "<a:lnT ", "<a:tcPr"] {
        assert_eq!(
            count(&xml, kept),
            count(&opened, kept),
            "{kept} changed by a merge"
        );
    }
    // The anchor reads back as the anchor, the rest as covered.
    let again = open(&saved).0;
    let t = table(&again, &id);
    assert_eq!(
        (t.rows[1].cells[0].grid_span, t.rows[1].cells[0].row_span),
        (2, 2)
    );
    assert!(t.rows[2].cells[1].h_merge && t.rows[2].cells[1].v_merge);
    assert_eq!(t.rows[1].cells[0].text, texts.join("\n"));
}

#[test]
fn catches_split_leaving_the_merge_flags_or_refusing_the_way_back_to_the_original_grid() {
    // Catches: Split Cells on a merged cell leaving `hMerge` / `vMerge` or the spans on the cells, so the saved table
    // still reads as merged; and a split into another size, or of an unmerged cell, silently doing something else.
    let (mut ed, id) = open(IDS);
    ed.dispatch_command("tablelayout.merge", &range(1, 0, 2, 1))
        .expect("merge");
    let merged = table(&ed, &id);
    let merged_shape = shape(&ed, &id);
    let at = |extra: Value| {
        let mut args = json!({ "cellRow": 1, "cellCol": 0 });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    refused_with(
        ed.dispatch_command("tablelayout.split", &at(json!({ "cols": 3, "rows": 1 }))),
        "table_split_unsupported",
    );
    refused_with(
        ed.dispatch_command("tablelayout.split", &at(json!({ "cols": 0, "rows": 2 }))),
        "table_split_size",
    );
    refused_with(
        ed.dispatch_command(
            "tablelayout.split",
            &json!({ "cellRow": 0, "cellCol": 0, "cols": 2, "rows": 1 }),
        ),
        "table_split_unsupported",
    );
    assert_eq!(shape(&ed, &id), merged_shape, "a refusal changed the table");
    ed.dispatch_command("tablelayout.split", &at(json!({ "cols": 2, "rows": 2 })))
        .expect("split");
    let t = table(&ed, &id);
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate() {
            assert_eq!(
                (
                    cell.grid_span.max(1),
                    cell.row_span.max(1),
                    cell.h_merge,
                    cell.v_merge
                ),
                (1, 1, false, false),
                "cell {r},{c} is still merged"
            );
        }
    }
    assert_eq!(
        t.rows[1].cells[0].text, merged.rows[1].cells[0].text,
        "the text left the cell it was merged into"
    );
    let xml = slide_xml(&save(&ed, IDS));
    for gone in ["gridSpan=", "rowSpan=", "hMerge=", "vMerge="] {
        assert_eq!(count(&xml, gone), 0, "{gone} stayed after the split");
    }
}

#[test]
fn catches_merge_accepting_a_selection_that_is_not_one_rectangle_of_whole_cells() {
    // Catches: Merge Cells over cells that are not a rectangle, that cut through an existing merge, or that are one cell,
    // being clamped, half applied or ignored instead of refused with its reason, with the table and the history as they were.
    let (mut ed, id) = open(IDS);
    ed.dispatch_command("tablelayout.merge", &range(1, 0, 2, 1))
        .expect("merge");
    let before = shape(&ed, &id);
    refused_with(
        ed.dispatch_command(
            "tablelayout.merge",
            &json!({ "cells": [[3, 0], [3, 1], [4, 0]] }),
        ),
        "table_merge_shape",
    );
    refused_with(
        ed.dispatch_command("tablelayout.merge", &range(0, 0, 1, 1)),
        "table_merge_partial",
    );
    refused_with(
        ed.dispatch_command("tablelayout.merge", &range(3, 0, 3, 0)),
        "table_merge_single",
    );
    refused_with(
        ed.dispatch_command("tablelayout.merge", &range(1, 0, 2, 1)),
        "table_merge_single",
    );
    refused_with(
        ed.dispatch_command("tablelayout.merge", &range(0, 0, 9, 1)),
        "table_cell_range",
    );
    assert_eq!(shape(&ed, &id), before, "a refusal changed the table");
    // The merge is the only step in the history.
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert!(!ed.can_undo(), "a refusal left an undo step");
}

#[test]
fn catches_a_merge_or_alignment_not_undone_whole_by_one_undo() {
    // Catches: Merge Cells or an alignment recorded as several history steps (the spans, then the text), or Undo leaving
    // the spans, the moved text or the anchor behind.
    let (mut ed, id) = open(IDS);
    let before = shape(&ed, &id);
    ed.dispatch_command("tablelayout.merge", &range(0, 0, 1, 1))
        .expect("merge");
    assert_ne!(shape(&ed, &id), before);
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(shape(&ed, &id), before, "Undo did not restore the table");
    assert!(!ed.can_undo(), "a merge took more than one undo step");
    ed.dispatch_command("edit.redo", &Value::Null)
        .expect("redo");
    assert_eq!(table(&ed, &id).rows[0].cells[0].grid_span, 2);

    let (mut ed, id) = open(IDS);
    ed.dispatch_command(
        "tablelayout.anchor-middle",
        &json!({ "cellRow": 2, "cellCol": 1 }),
    )
    .expect("anchor");
    assert_eq!(
        table(&ed, &id).rows[2].cells[1].anchor,
        Some(CellAnchor::Middle)
    );
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_ne!(
        table(&ed, &id).rows[2].cells[1].anchor,
        Some(CellAnchor::Middle)
    );
    assert!(!ed.can_undo(), "an alignment took more than one undo step");
}

#[test]
fn catches_cell_anchor_not_written_to_tcpr_or_dropping_the_cells_other_properties() {
    // Catches: Align Bottom / Center Vertically writing `anchor` on the wrong cell or on a bare new `a:tcPr`, replacing the
    // cell's properties (borders, margins, fill), or not reading back so the painter and the ribbon never see it.
    let (mut ed, id) = open(PLAIN);
    let opened = slide_xml(PLAIN);
    ed.dispatch_command(
        "tablelayout.anchor-bottom",
        &json!({ "cellRow": 1, "cellCol": 0 }),
    )
    .expect("align bottom");
    let saved = save(&ed, PLAIN);
    let xml = slide_xml(&saved);
    assert_eq!(count(&xml, r#"anchor="b""#), 1, "one cell was aligned");
    for kept in [r#"marT="45720""#, "<a:lnL ", "<a:solidFill>"] {
        assert_eq!(
            count(&xml, kept),
            count(&opened, kept),
            "{kept} changed by an alignment"
        );
    }
    let t = table(&open(&saved).0, &id);
    assert_eq!(t.rows[1].cells[0].anchor, Some(CellAnchor::Bottom));
    assert_ne!(
        t.rows[1].cells[1].anchor,
        Some(CellAnchor::Bottom),
        "the neighbour was aligned too"
    );
    // The whole table when no cell is named, a range when there is one.
    let (mut ed, id) = open(IDS);
    ed.dispatch_command("tablelayout.anchor-middle", &Value::Null)
        .expect("whole table");
    let t = table(&ed, &id);
    assert!(t
        .rows
        .iter()
        .flat_map(|r| &r.cells)
        .all(|c| c.anchor == Some(CellAnchor::Middle)));
    let again = table(&open(&save(&ed, IDS)).0, &id);
    assert!(
        again
            .rows
            .iter()
            .flat_map(|r| &r.cells)
            .all(|c| c.anchor == Some(CellAnchor::Middle)),
        "a cell lost its alignment on save"
    );
}

#[test]
fn catches_the_grid_columns_losing_their_col_id_or_inserted_columns_sharing_one() {
    // Catches: the table writer rebuilding `a:tblGrid` with bare `a:gridCol`s so every edit drops the authored
    // `a16:colId`s (#1279); a column made by Insert Left / Right copying its source's id so two columns of a table share
    // one; an id changing on reopen; and a column made up with no source getting an id its source never had.
    let (mut ed, id) = open(IDS);
    let opened = ext_ids(&slide_xml(IDS), "a16:colId");
    assert_eq!(opened, [20000, 20001]);
    // An edit that changes no column keeps the ids.
    ed.session
        .host
        .set_slide_cell_text(0, Some(&id), None, 1, 1, "edited")
        .expect("edit a cell");
    assert_eq!(
        ext_ids(&slide_xml(&save(&ed, IDS)), "a16:colId"),
        opened,
        "a text edit dropped the column ids"
    );
    ed.dispatch_command(
        "tablelayout.col-right",
        &json!({ "cellRow": 0, "cellCol": 0 }),
    )
    .expect("right of 0");
    ed.dispatch_command(
        "tablelayout.col-left",
        &json!({ "cellRow": 0, "cellCol": 2 }),
    )
    .expect("left of the old 1");
    ed.dispatch_command(
        "tablelayout.col-right",
        &json!({ "cellRow": 0, "cellCol": 3 }),
    )
    .expect("right of the last");
    let saved = save(&ed, IDS);
    let ids = ext_ids(&slide_xml(&saved), "a16:colId");
    assert_eq!(ids.len(), 5, "{ids:?}");
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 5, "two columns share an id: {ids:?}");
    for old in &opened {
        assert!(ids.contains(old), "column id {old} was changed: {ids:?}");
    }
    assert!(
        ids.iter().all(|i| opened.contains(i) || *i > 20001),
        "a new id is not above the table's largest: {ids:?}"
    );
    // Deterministic, and stable across a reopen and save.
    assert_eq!(ids, ext_ids(&slide_xml(&save(&ed, IDS)), "a16:colId"));
    let again = open(&saved).0;
    assert_eq!(
        ext_ids(&slide_xml(&save(&again, &saved)), "a16:colId"),
        ids,
        "ids changed on reopen"
    );
    // A table whose columns had no id gets none on the columns it adds.
    let (mut plain, _) = open(PLAIN);
    plain
        .dispatch_command(
            "tablelayout.col-right",
            &json!({ "cellRow": 0, "cellCol": 0 }),
        )
        .expect("insert");
    assert_eq!(
        count(&slide_xml(&save(&plain, PLAIN)), "a16:colId"),
        0,
        "a column id appeared from nowhere"
    );
}

#[test]
fn catches_a_table_made_by_merge_and_split_not_surviving_a_save_with_its_other_content() {
    // Catches: the saved merged table dropping what the merge did not touch: another row's text, the row ids, or the
    // table's own properties, so a merge corrupts the rest of the table.
    let (mut ed, id) = open(IDS);
    let opened = slide_xml(IDS);
    let rows_before: Vec<String> = table(&ed, &id)
        .rows
        .iter()
        .map(|r| r.cells[0].text.clone())
        .collect();
    ed.dispatch_command("tablelayout.merge", &range(2, 0, 3, 1))
        .expect("merge");
    let xml = slide_xml(&save(&ed, IDS));
    assert_eq!(
        ext_ids(&xml, "a16:rowId"),
        ext_ids(&opened, "a16:rowId"),
        "a merge changed the row ids"
    );
    assert_eq!(count(&xml, "<a:tblPr"), count(&opened, "<a:tblPr"));
    let t = table(&open(&save(&ed, IDS)).0, &id);
    for r in [0, 1, 4, 5] {
        assert_eq!(t.rows[r].cells[0].text, rows_before[r], "row {r} changed");
    }
}

#[test]
fn catches_a_merged_cell_that_cannot_be_merged_with_the_cells_beside_it() {
    // Catches: a range holding a whole merged cell and more cells refused, or merged with the old span left in the middle.
    let (mut ed, id) = open(IDS);
    ed.select_elements([id.clone()]);
    for (args, want) in [
        (range(0, 0, 1, 1), [1, 1, 2, 2]),
        (range(0, 0, 2, 1), [1, 1, 3, 4]),
    ] {
        ed.dispatch_command("tablelayout.merge", &args)
            .expect("merge");
        let xml = slide_xml(&save(&ed, IDS));
        let marks = ["gridSpan=", "rowSpan=", "hMerge=", "vMerge="].map(|m| count(&xml, m));
        assert_eq!(marks, want, "{xml}");
    }
}
