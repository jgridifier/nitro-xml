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
