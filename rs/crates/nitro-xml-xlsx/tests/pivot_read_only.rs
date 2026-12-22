// SPDX-License-Identifier: MIT
//! A PivotTable is shown, never changed: typing into it is refused with Excel's message and the
//! pivot parts survive an edit-and-save byte for byte.
use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;
use std::collections::BTreeMap;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../../fixtures/real/xlsx/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn pivot_parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = ZipPackage::open(bytes).unwrap();
    let names: Vec<String> = zip
        .part_names()
        .filter(|n| n.starts_with("xl/pivotTables/") || n.starts_with("xl/pivotCache/"))
        .map(str::to_owned)
        .collect();
    names
        .into_iter()
        .map(|n| {
            let data = zip.read(&n).unwrap().unwrap();
            (n, data)
        })
        .collect()
}

#[test]
fn typing_into_a_pivot_is_refused_and_the_pivot_parts_survive_save() {
    // Catches: an edit slipping into a PivotTable's cached cells (the next refresh would erase it),
    // or the save rewriting pivotTables/* and pivotCache/* so Excel sees a changed pivot.
    for (file, sheet, pivot_cell, free_cell) in [
        // Tabelle2: A3:D7 (row, col are 0-based); Tabelle3 has a report filter at A1:B1.
        (
            "poi-ExcelPivotTableSample.xlsx",
            1u32,
            (4u32, 1u32),
            (20u32, 8u32),
        ),
        ("poi-ExcelPivotTableSample.xlsx", 2, (0, 1), (20, 8)),
        ("poi-WithChartSheet.xlsx", 3, (6, 1), (30, 8)),
        ("poi-DataTableCities.xlsx", 2, (8, 2), (40, 12)),
    ] {
        let book = fixture(file);
        let want = pivot_parts(&book);
        assert!(!want.is_empty(), "{file} has pivot parts");
        let mut s = EditorSession::open(&book).unwrap();
        // The model snapshot lists the cells an edit touched: a refused edit must leave it as it was.
        let before = s.host().model_snapshot();

        let err = s
            .apply_raw(
                "setCellInput",
                json!({"sheet": sheet, "row": pivot_cell.0, "col": pivot_cell.1, "text": "x"}),
            )
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("We can't change this part of the PivotTable."),
            "{file}: {err}"
        );
        assert_eq!(
            s.host().model_snapshot(),
            before,
            "{file}: a refused edit touched the model"
        );

        // Typing starts from begin_edit: it refuses too, so no editor opens on the pivot cell.
        let target = SelectionTarget::cell(sheet, pivot_cell.0, pivot_cell.1);
        match s.begin_edit(&target, Some("x".into())) {
            Err(EditError::Refused { code, .. }) => assert_eq!(code, "pivot_cell_read_only"),
            other => panic!("{file}: begin_edit on a pivot cell gave {other:?}"),
        }
        assert!(
            !s.cell().is_editing(),
            "{file}: an editor is open on a pivot cell"
        );

        // An edit beside the pivot still works, and the saved package keeps the pivot parts.
        s.apply_raw(
            "setCellInput",
            json!({"sheet": sheet, "row": free_cell.0, "col": free_cell.1, "text": "beside"}),
        )
        .unwrap();
        let saved = s.save(&book).unwrap();
        assert_eq!(
            pivot_parts(&saved),
            want,
            "{file}: pivot parts changed on save"
        );
    }
}

#[test]
fn structural_edits_through_a_pivot_are_refused_and_change_nothing() {
    // Catches: inserting, deleting, sorting, filtering, merging, filling or shifting cells through a
    // PivotTable moving the cached cells while the pivot parts (kept byte for byte) still say where
    // the pivot is, so Excel opens the file with a repair prompt.
    let book = fixture("poi-ExcelPivotTableSample.xlsx");
    let msg =
        "We can't make this change for the selected cells because it will affect a PivotTable.";
    // Tabelle2 (sheet 1): the pivot sits in rows 3..7, columns A..D (B5 is inside).
    let refused = [
        ("insertRows", json!({"sheet": 1, "at": 5, "count": 1})),
        ("deleteRows", json!({"sheet": 1, "at": 4, "count": 1})),
        ("insertColumns", json!({"sheet": 1, "at": 1, "count": 1})),
        ("deleteColumns", json!({"sheet": 1, "at": 0, "count": 1})),
        (
            "insertCells",
            json!({"sheet": 1, "range": "A1:C1", "shift": "down"}),
        ),
        (
            "insertCells",
            json!({"sheet": 1, "range": "B5:B5", "shift": "down"}),
        ),
        (
            "deleteCells",
            json!({"sheet": 1, "range": "B5:B5", "shift": "left"}),
        ),
        (
            "sortRange",
            json!({"sheet": 1, "row": 4, "col": 1, "range": "A4:D7"}),
        ),
        (
            "toggleAutoFilter",
            json!({"sheet": 1, "row": 4, "col": 1, "range": "A4:D7"}),
        ),
        (
            "mergeCells",
            json!({"sheet": 1, "range": "A5:B5", "mode": "merge"}),
        ),
        (
            "fillRange",
            json!({"sheet": 1, "range": "B5:B5", "direction": "down", "count": 1, "mode": "series"}),
        ),
    ];
    for (command, args) in refused {
        let mut s = EditorSession::open(&book).unwrap();
        let before = s.host().model_snapshot();
        let err = s.apply_raw(command, args).unwrap_err();
        assert!(err.to_string().contains(msg), "{command}: {err}");
        assert!(
            err.to_string().contains("pivot_would_move"),
            "{command}: {err}"
        );
        assert_eq!(
            s.host().model_snapshot(),
            before,
            "{command}: a refused edit touched the model"
        );
    }
    // Clearing a block over the pivot goes through the cell refusal.
    let mut s = EditorSession::open(&book).unwrap();
    let before = s.host().model_snapshot();
    let err = s
        .apply_raw(
            "setCellBlock",
            json!({"sheet": 1, "row": 4, "col": 1, "rows": [[""]], "from": 0}),
        )
        .unwrap_err();
    assert!(err.to_string().contains("PivotTable"), "{err}");
    assert_eq!(s.host().model_snapshot(), before);
    // Whole rows below the pivot and formatting a pivot cell are still allowed.
    let mut s = EditorSession::open(&book).unwrap();
    s.apply_raw("insertRows", json!({"sheet": 1, "at": 40, "count": 2}))
        .unwrap();
}

#[test]
fn a_pivot_moves_with_rows_and_columns_inserted_before_it() {
    // Catches: rows refused above a PivotTable, or inserted with the PivotTable's part still naming the old cells (Excel
    // then repairs the file), more of its part changed than the place, and an undo that leaves it moved.
    let book = fixture("poi-ExcelPivotTableSample.xlsx");
    let mut s = EditorSession::open(&book).unwrap();
    let at = |s: &EditorSession| {
        let p = &s.host().sheets[1].pivot_tables[0];
        nitro_xml_xlsx::address::format_range(&p.location)
    };
    let part = s.host().sheets[1].pivot_tables[0].part.clone().unwrap();
    let text = |bytes: &[u8]| {
        let mut p = nitro_xml_opc::opc::Package::open(bytes).unwrap();
        p.text(&part).unwrap().unwrap().to_owned()
    };
    let (was, before) = (at(&s), s.host().model_snapshot());
    let r = nitro_xml_xlsx::address::parse_range(&was).unwrap();
    let go = |rows: u32, cols: u32| {
        let mut r = r.clone();
        r.start.row += rows;
        r.end.row += rows;
        r.start.col += cols;
        r.end.col += cols;
        nitro_xml_xlsx::address::format_range(&r)
    };
    s.apply_raw("insertRows", json!({"sheet": 1, "at": 0, "count": 2}))
        .unwrap();
    s.apply_raw("insertColumns", json!({"sheet": 1, "at": 0, "count": 1}))
        .unwrap();
    s.apply_raw("deleteRows", json!({"sheet": 1, "at": 0, "count": 1}))
        .unwrap();
    assert_eq!(at(&s), go(1, 1));
    let saved = s.save(&book).unwrap();
    let old = format!("ref=\"{was}\"");
    assert_eq!(
        text(&saved),
        text(&book).replacen(&old, &format!("ref=\"{}\"", go(1, 1)), 1)
    );
    let again = EditorSession::open(&saved).unwrap();
    assert_eq!(at(&again), go(1, 1));
    for _ in 0..3 {
        s.dispatch_chrome(
            "edit.undo",
            &nitro_xml_xlsx::editor::SelectionTarget::cell(0, 0, 0),
        )
        .unwrap();
    }
    assert_eq!((at(&s), s.host().model_snapshot()), (was, before));
}
