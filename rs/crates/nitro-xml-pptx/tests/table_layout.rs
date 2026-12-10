// SPDX-License-Identifier: MIT
//! Table Layout commands (Insert Above / Below / Left / Right, Delete Rows / Columns): what each does to the model,
//! to the saved `a:tbl`, and to the undo history.
use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::table::TableModel;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::save_pptx;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/pptxgenjs.pptx");

/// An editor on the fixture's 2 x 2 table (rows "Name", "Value" / "Alpha", "42"), with the table selected.
fn open() -> (PptxEditor, String) {
    let mut ed = PptxEditor::open(DECK).expect("open");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("the fixture has a table")
        .id
        .clone();
    ed.select_elements([id.clone()]);
    (ed, id)
}

fn table(ed: &PptxEditor, id: &str) -> Option<TableModel> {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.table.clone())
}

type Outline = Option<(
    Vec<f64>,
    Vec<(Option<usize>, Vec<(String, Option<(usize, usize)>)>)>,
)>;

/// The table as the cells and rows it holds. A table restored from an undo snapshot spells a one-cell span as 0, so the
/// spans are not compared.
fn outline(ed: &PptxEditor, id: &str) -> Outline {
    table(ed, id).map(|t| {
        let rows = t
            .rows
            .iter()
            .map(|r| {
                let cells = r.cells.iter().map(|c| (c.text.clone(), c.source)).collect();
                (r.source_row, cells)
            })
            .collect();
        (t.column_widths, rows)
    })
}

fn slide_xml(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("text")
        .expect("slide part")
        .to_owned()
}

fn saved_xml(ed: &PptxEditor) -> String {
    slide_xml(&save_pptx(&ed.session.host, DECK).expect("save"))
}

fn at(ed: &mut PptxEditor, command: &str, row: u32, col: u32) -> Result<(), EditError> {
    ed.dispatch_command(command, &json!({ "cellRow": row, "cellCol": col }))
}

fn count(xml: &str, needle: &str) -> usize {
    xml.matches(needle).count()
}

#[test]
fn catches_insert_above_and_below_adding_a_bare_row_instead_of_a_copy_of_the_caret_row() {
    // Catches: Insert Above / Below adding a bare 40px row with no cell properties or run size, or copying the neighbour
    // row instead of the row the caret is in, so the new row does not look like the one it was inserted from.
    let (mut ed, id) = open();
    let before = slide_xml(DECK);
    at(&mut ed, "tablelayout.row-above", 1, 0).expect("insert above");
    let t = table(&ed, &id).expect("table");
    assert_eq!(t.rows.len(), 3);
    assert_eq!(
        t.rows[1].source_row,
        Some(1),
        "the new row is not row 1's copy"
    );
    for (c, cell) in t.rows[1].cells.iter().enumerate() {
        assert_eq!(
            cell.source,
            Some((1, c)),
            "cell {c} is not a copy of the caret row's cell"
        );
        assert_eq!(cell.text, "", "a copied cell kept its text");
    }
    assert_eq!(
        t.rows[2].cells[0].text, "Alpha",
        "the caret row moved or changed"
    );
    at(&mut ed, "tablelayout.row-below", 0, 1).expect("insert below");
    let t = table(&ed, &id).expect("table");
    assert_eq!(t.rows.len(), 4);
    assert_eq!(
        t.rows[1].source_row,
        Some(0),
        "Insert Below did not copy row 0"
    );
    assert_eq!(t.rows[0].cells[0].text, "Name");
    assert_eq!(t.rows[1].cells[1].source, Some((0, 1)));
    let xml = saved_xml(&ed);
    assert_eq!(count(&xml, "<a:tr "), 4);
    assert_eq!(
        count(&xml, r#"marT="45720""#),
        count(&before, r#"marT="45720""#) + 4,
        "the inserted rows lost the cell properties"
    );
    assert_eq!(
        count(&xml, r#"sz="1200""#),
        count(&before, r#"sz="1200""#) + 4,
        "the inserted rows' empty cells lost the text size"
    );
    let again =
        PptxEditor::open(&save_pptx(&ed.session.host, DECK).expect("save")).expect("reopen");
    let t = table(&again, &id).expect("reopened table");
    let texts: Vec<&str> = t.rows.iter().map(|r| r.cells[0].text.as_str()).collect();
    assert_eq!(texts, ["Name", "", "", "Alpha"]);
}

#[test]
fn catches_insert_left_and_right_adding_a_bare_column_instead_of_a_copy_of_the_caret_column() {
    // Catches: Insert Left / Right adding cells with no cell properties or run size, copying the wrong neighbour
    // column, or leaving the `a:tblGrid` one `a:gridCol` short of the cells.
    let (mut ed, id) = open();
    let before = slide_xml(DECK);
    at(&mut ed, "tablelayout.col-left", 0, 1).expect("insert left");
    let t = table(&ed, &id).expect("table");
    assert_eq!(t.column_widths.len(), 3);
    for (r, row) in t.rows.iter().enumerate() {
        assert_eq!(row.cells.len(), 3);
        assert_eq!(
            row.cells[1].source,
            Some((r, 1)),
            "row {r}: the new cell is not a copy of the caret column's"
        );
        assert_eq!(row.cells[1].text, "");
        assert_eq!(
            row.cells[2].text,
            if r == 0 { "Value" } else { "42" },
            "the caret column moved or changed"
        );
    }
    at(&mut ed, "tablelayout.col-right", 0, 0).expect("insert right");
    let t = table(&ed, &id).expect("table");
    assert_eq!(t.column_widths.len(), 4);
    assert_eq!(
        t.rows[0].cells[1].source,
        Some((0, 0)),
        "Insert Right did not copy column 0"
    );
    assert_eq!(t.rows[1].cells[0].text, "Alpha");
    let xml = saved_xml(&ed);
    assert_eq!(count(&xml, "<a:gridCol "), 4);
    assert_eq!(count(&xml, "<a:tc>"), 8);
    assert_eq!(
        count(&xml, r#"marT="45720""#),
        count(&before, r#"marT="45720""#) + 4,
        "the inserted columns lost the cell properties"
    );
    assert_eq!(
        count(&xml, r#"sz="1200""#),
        count(&before, r#"sz="1200""#) + 4,
        "the inserted columns' empty cells lost the text size"
    );
}

#[test]
fn catches_delete_rows_and_columns_removing_the_wrong_one_or_leaving_the_table_without_cells() {
    // Catches: Delete Rows / Columns removing a row or column other than the caret's, and deleting the only row or
    // column leaving a table with no cells instead of removing the table (as PowerPoint does).
    let (mut ed, id) = open();
    at(&mut ed, "tablelayout.delete-row", 0, 1).expect("delete row");
    let t = table(&ed, &id).expect("table");
    assert_eq!((t.rows.len(), t.column_widths.len()), (1, 2));
    assert_eq!(t.rows[0].cells[0].text, "Alpha", "the wrong row went");
    at(&mut ed, "tablelayout.delete-column", 0, 0).expect("delete column");
    let t = table(&ed, &id).expect("table");
    assert_eq!((t.rows.len(), t.column_widths.len()), (1, 1));
    assert_eq!(t.rows[0].cells[0].text, "42", "the wrong column went");
    let xml = saved_xml(&ed);
    assert_eq!((count(&xml, "<a:tr "), count(&xml, "<a:gridCol ")), (1, 1));

    at(&mut ed, "tablelayout.delete-row", 0, 0).expect("delete the only row");
    assert!(
        table(&ed, &id).is_none(),
        "the table stayed after its only row went"
    );
    assert_eq!(
        count(&saved_xml(&ed), "<a:tbl>"),
        0,
        "the saved slide still holds the table"
    );
    assert_eq!(
        ed.selection.primary_id(),
        None,
        "the deleted table is still selected"
    );

    let (mut ed, id) = open();
    at(&mut ed, "tablelayout.delete-column", 1, 0).expect("delete column");
    at(&mut ed, "tablelayout.delete-column", 0, 0).expect("delete the only column");
    assert!(
        table(&ed, &id).is_none(),
        "the table stayed after its only column went"
    );

    // With no cell picked the whole table is selected, so every row (every column) goes with it.
    let (mut ed, id) = open();
    ed.dispatch_command("tablelayout.delete-row", &Value::Null)
        .expect("delete rows");
    assert!(
        table(&ed, &id).is_none(),
        "Delete Rows on a whole-table selection left the table"
    );
}

#[test]
fn catches_a_table_layout_command_taking_more_than_one_undo_step_or_undo_not_restoring_the_table() {
    // Catches: an insert or delete recorded as several history steps (the row, then its cells), or Undo leaving the
    // table with the row, column or cells it had after the command.
    for command in [
        "tablelayout.row-above",
        "tablelayout.row-below",
        "tablelayout.col-left",
        "tablelayout.col-right",
        "tablelayout.delete-row",
        "tablelayout.delete-column",
    ] {
        let (mut ed, id) = open();
        let before = outline(&ed, &id);
        at(&mut ed, command, 1, 1).unwrap_or_else(|e| panic!("{command}: {e}"));
        assert_ne!(outline(&ed, &id), before, "{command} changed nothing");
        ed.dispatch_command("edit.undo", &Value::Null)
            .expect("undo");
        assert_eq!(
            outline(&ed, &id),
            before,
            "{command}: Undo did not restore the table"
        );
        assert!(!ed.can_undo(), "{command} took more than one undo step");
        ed.dispatch_command("edit.redo", &Value::Null)
            .expect("redo");
        assert_ne!(outline(&ed, &id), before, "{command}: Redo did not redo");
    }
    // Deleting the last row removes the table: still one step.
    let (mut ed, id) = open();
    at(&mut ed, "tablelayout.delete-row", 0, 0).expect("delete row");
    at(&mut ed, "tablelayout.delete-row", 0, 0).expect("delete the last row");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        table(&ed, &id).map(|t| t.rows.len()),
        Some(1),
        "Undo did not bring the table back"
    );
}

#[test]
fn catches_a_refused_table_layout_command_changing_the_deck_or_the_history() {
    // Catches: a row or column that is not in the table, or a selection that is not a table, being clamped, ignored or
    // half applied instead of refused with its reason, with the deck as it was and nothing to undo.
    let (mut ed, id) = open();
    let before = outline(&ed, &id);
    let refused = |r: Result<(), EditError>, want: &str| match r {
        Err(EditError::Refused { code, .. }) => assert_eq!(code, want),
        other => panic!("expected {want}, got {other:?}"),
    };
    refused(
        at(&mut ed, "tablelayout.row-above", 5, 0),
        "table_cell_range",
    );
    refused(
        at(&mut ed, "tablelayout.col-right", 0, 9),
        "table_cell_range",
    );
    refused(
        at(&mut ed, "tablelayout.delete-row", 2, 0),
        "table_cell_range",
    );
    ed.selection.clear();
    refused(
        at(&mut ed, "tablelayout.row-below", 0, 0),
        "table_not_selected",
    );
    assert_eq!(outline(&ed, &id), before);
    assert!(!ed.can_undo(), "a refusal left an undo step");
    assert!(
        !ed.session.host.is_dirty(),
        "a refusal changed the document"
    );
}

/// The `val` of every `a16:rowId` in the slide, in document order.
fn row_ids(xml: &str) -> Vec<u32> {
    xml.split("<a16:rowId")
        .skip(1)
        .map(|rest| {
            let val = rest.split("val=\"").nth(1).expect("a val");
            val.split('"').next().unwrap().parse().expect("a u32 id")
        })
        .collect()
}

#[test]
fn catches_an_inserted_row_copying_the_row_id_of_the_row_it_came_from() {
    // Catches: Insert Above / Below and Tab-adds-row copying the source row's `a16:rowId` extension as it was, so two rows
    // of one table share an id (PowerPoint may repair the file, and co-authoring loses the rows' identity); also an
    // existing id changing, or an id not surviving a save and reopen.
    const IDS: &[u8] = include_bytes!(
        "../../../../fixtures/upstream/pptx/e0dce36d2088_table-paragraph-layout.pptx"
    );
    let mut ed = PptxEditor::open(IDS).expect("open");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("table")
        .id
        .clone();
    ed.select_elements([id.clone()]);
    let opened = row_ids(&slide_xml(IDS));
    assert_eq!(opened, [10000, 10001, 10002, 10003, 10004, 10005]);
    at(&mut ed, "tablelayout.row-above", 2, 0).expect("above");
    at(&mut ed, "tablelayout.row-below", 0, 0).expect("below");
    at(&mut ed, "tablelayout.col-left", 1, 0).expect("left");
    at(&mut ed, "tablelayout.col-right", 1, 1).expect("right");
    let last = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.table.as_ref())
        .map(|t| t.rows.len() - 1)
        .expect("rows") as u32;
    ed.session
        .host
        .insert_slide_row(0, Some(&id), None, last, "below", true)
        .expect("Tab adds a row");
    let saved = save_pptx(&ed.session.host, IDS).expect("save");
    let ids = row_ids(&slide_xml(&saved));
    assert_eq!(ids.len(), 9, "3 rows were added");
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "two rows share an id: {ids:?}");
    for old in &opened {
        assert!(ids.contains(old), "row id {old} was changed: {ids:?}");
    }
    assert!(
        ids.iter().all(|i| *i > 10005 || opened.contains(i)),
        "{ids:?}"
    );
    let again = save_pptx(
        &PptxEditor::open(&saved).expect("reopen").session.host,
        &saved,
    )
    .expect("save again");
    assert_eq!(row_ids(&slide_xml(&again)), ids, "ids changed on reopen");
}
