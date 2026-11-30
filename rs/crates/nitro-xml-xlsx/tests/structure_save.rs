// SPDX-License-Identifier: MIT
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_xlsx::edit::{host::XlsxHost, shift};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::write::save_xlsx;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn value(host: &XlsxHost, row: u32, col: u32) -> DumpCellValue {
    host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .map(|c| c.value.clone())
        .unwrap_or(DumpCellValue::Null)
}

#[test]
fn structural_first_edit_roundtrip() {
    // Catches: first structural edits saving original bytes or dropping cross-sheet/name rewrites (#678).
    for registry_path in [false, true] {
        for (command, row, col, expected_formula, expected_name) in [
            (
                "insertColumns",
                4,
                3,
                "SUM(Sheet1!D5:E6)",
                "Sheet1!$D$5:$E$6,Sheet1!$D$8:$E$9",
            ),
            (
                "deleteRows",
                3,
                2,
                "SUM(Sheet1!C4:D5)",
                "Sheet1!$C$4:$D$5,Sheet1!$C$7:$D$8",
            ),
        ] {
            let mut host = XlsxHost::open(FIXTURE).unwrap();
            assert_eq!(save_xlsx(&host, FIXTURE).unwrap(), FIXTURE);
            let old = value(&host, 4, 2);
            assert_ne!(old, DumpCellValue::Null);
            if registry_path {
                let mut registry = CommandRegistry::default();
                shift::register_shift_commands(&mut registry);
                registry
                    .run(
                        command,
                        &mut host,
                        &serde_json::json!({"sheet":0,"at":2,"count":1}),
                    )
                    .unwrap();
            } else if command == "insertColumns" {
                shift::insert_columns(&mut host, 0, 2, 1).unwrap();
            } else {
                shift::delete_rows(&mut host, 0, 2, 1).unwrap();
            }
            let bytes = save_xlsx(&host, FIXTURE).unwrap();
            let reopened = XlsxHost::open(&bytes).unwrap();
            assert_eq!(
                value(&reopened, row, col),
                old,
                "{command}, registry={registry_path}"
            );
            if command == "insertColumns" {
                assert_eq!(value(&reopened, 4, 2), DumpCellValue::Null);
            }
            assert_eq!(
                reopened.sheets[1].cells[0].formula.as_deref(),
                Some(expected_formula)
            );
            assert_eq!(reopened.workbook.defined_names[0].formula, expected_name);
            assert_eq!(
                host.dirty_sheets.iter().copied().collect::<Vec<_>>(),
                vec![0, 1]
            );
            assert!(host.workbook_dirty);
        }
    }
}

#[test]
fn sample_shift_does_not_dirty_workbook_part() {
    // Catches: fixing first-edit saves by marking unrelated workbook parts dirty (#678, #68).
    let original = include_bytes!("../../../../demo/samples/sample.xlsx");
    let mut host = XlsxHost::open(original).unwrap();
    assert_eq!(save_xlsx(&host, original).unwrap(), original);
    shift::insert_columns(&mut host, 0, 2, 1).unwrap();
    assert!(!host.workbook_dirty);
    let saved = save_xlsx(&host, original).unwrap();
    let reopened = XlsxHost::open(&saved).unwrap();
    assert_eq!(value(&reopened, 4, 2), DumpCellValue::Null);
    assert_eq!(value(&reopened, 4, 3), DumpCellValue::Number(15.0));
}
