// SPDX-License-Identifier: MIT
//! Structured references to Excel tables calculate in the live editor (found by the IB-model product test).
use std::time::Duration;

use nitro_xml_xlsx::editor::{EditorSession, WarmProgress};
use nitro_xml_xlsx::model::DumpCellValue;
use serde_json::json;

const COMPS: &[u8] = include_bytes!("../../../../fixtures/product-test/xlsx/comps.xlsx");

fn open() -> EditorSession {
    let mut s = EditorSession::open(COMPS).expect("open");
    while matches!(
        s.warm_calc(Duration::from_millis(50)),
        WarmProgress::Working(_)
    ) {}
    s
}

fn num(s: &EditorSession, row: u32, col: u32) -> f64 {
    let cell = s.host().sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .unwrap_or_else(|| panic!("cell {row},{col}"));
    match &cell.value {
        DumpCellValue::Number(n) => *n,
        DumpCellValue::NumberRaw(t) => t.parse().expect("number"),
        other => panic!("cell {row},{col} = {other:?}"),
    }
}

#[test]
fn catches_table_formulas_name_errors_and_stale_after_an_edit() {
    // Catches: the editor's calc engine built without the sheet's tables, so `Comps[[#This Row],[Price]]` and
    // `MEDIAN(Comps[EV/EBITDA])` were #NAME? in a file with no cached values, and kept their old cached value after a
    // price was edited (a comps sheet showing stale market caps and multiples, saved as such).
    let mut s = open();
    // Row 5 (index 4): Market cap (E) = Price (C) * Shares (D); EV (H) = cap + debt - cash.
    let (price, shares) = (num(&s, 4, 2), num(&s, 4, 3));
    assert!((num(&s, 4, 4) - price * shares).abs() < 1e-9);
    let median_before = num(&s, 18, 12); // Median EV/EBITDA, M19
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": 4, "col": 2, "text": "1000"}),
    )
    .expect("edit price");
    assert!(
        (num(&s, 4, 4) - 1000.0 * shares).abs() < 1e-6,
        "market cap did not follow the price"
    );
    let ev = num(&s, 4, 4) + num(&s, 4, 5) - num(&s, 4, 6);
    assert!((num(&s, 4, 7) - ev).abs() < 1e-6, "EV did not follow");
    assert!(
        (num(&s, 4, 12) - ev / num(&s, 4, 9)).abs() < 1e-9,
        "EV/EBITDA did not follow"
    );
    assert_ne!(
        num(&s, 18, 12),
        median_before,
        "the median over the table column did not follow"
    );
}
