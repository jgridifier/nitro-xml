// SPDX-License-Identifier: MIT
//! `NOW` and `TODAY` read the clock the product runs on, a date result gets the date format Excel gives it,
//! and a typed year-first date is a date (#1258).
#![cfg(not(target_arch = "wasm32"))]

mod common;

use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::numfmt::{parse_cell_input, CellValue, FormatOptions};
use nitro_xml_xlsx::pin_clock;
use serde_json::json;

fn session() -> (EditorSession, Vec<u8>) {
    let bytes = common::workbook("");
    (EditorSession::open(&bytes).expect("open"), bytes)
}

fn enter(s: &mut EditorSession, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({"sheet":0,"row":row,"col":col,"text":text}),
    )
    .expect("enter");
}

fn number(s: &EditorSession, row: u32, col: u32) -> f64 {
    let cell = s
        .host()
        .sheet(0)
        .unwrap()
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .unwrap_or_else(|| panic!("no cell at {row},{col}"));
    match &cell.value {
        DumpCellValue::Number(n) => *n,
        other => panic!("expected a number at {row},{col}, got {other:?}"),
    }
}

fn format_of(s: &EditorSession, row: u32, col: u32) -> String {
    let host = s.host();
    let id = host
        .sheet(0)
        .unwrap()
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| c.style_id);
    nitro_xml_xlsx::styles::style_at(&host.workbook.styles, id)
        .num_fmt
        .clone()
}

/// Local clock seconds of `m/d/yyyy hh:mm` (an en-US date text and a time of day), through the entry parser
/// so the expected serials do not come from the code under test.
fn secs_of(date: &str, hours: i64, minutes: i64) -> (i64, f64) {
    let CellValue::Number(serial) = parse_cell_input(date, &FormatOptions::default()).value else {
        panic!("{date} is not a date");
    };
    let secs = (serial as i64 - 25_569) * 86_400 + hours * 3600 + minutes * 60;
    (secs, serial)
}

const F9: &str = "formulas.calculate-now";

#[test]
fn catches_now_and_today_reading_the_harness_pin_instead_of_the_clock_they_run_on() {
    // Catches: NOW()/TODAY() frozen at the harness's 2026-10-03 12:00 (the demo showed 10/3/2026 12:00 and
    // `=TODAY()+30` as 46328 on Dec 9): a value must follow the clock at entry, on F9, and on open.
    let target = SelectionTarget::cell(0, 0, 0);
    let (secs_a, day_a) = secs_of("5/17/2031", 8, 30);
    let (secs_b, day_b) = secs_of("5/18/2031", 9, 0);
    let (secs_c, day_c) = secs_of("6/1/2031", 23, 59);

    let (mut s, bytes) = session();
    let pin = pin_clock(secs_a);
    enter(&mut s, 0, 3, "=TODAY()");
    enter(&mut s, 1, 3, "=NOW()");
    enter(&mut s, 2, 3, "=TODAY()+30");
    assert_eq!(number(&s, 0, 3), day_a);
    assert!((number(&s, 1, 3) - (day_a + 8.5 / 24.0)).abs() < 1e-9);
    assert_eq!(number(&s, 2, 3), day_a + 30.0);
    drop(pin);

    // F9: the next morning, with nothing edited.
    let pin = pin_clock(secs_b);
    s.dispatch_chrome(F9, &target).expect("calculate now");
    assert_eq!(number(&s, 0, 3), day_b, "F9 must refresh TODAY()");
    assert!((number(&s, 1, 3) - (day_b + 9.0 / 24.0)).abs() < 1e-9);
    assert_eq!(number(&s, 2, 3), day_b + 30.0);
    // A later unrelated edit recalculates the volatile cells too.
    drop(pin);
    let pin = pin_clock(secs_c);
    enter(&mut s, 5, 3, "1");
    assert_eq!(
        number(&s, 0, 3),
        day_c,
        "any recalculation must refresh TODAY()"
    );
    let saved = s.save_settled(&bytes).expect("save");
    drop(pin);

    // Open the saved file on another day: the stored value is stale, the opened one is not.
    let (secs_d, day_d) = secs_of("7/4/2031", 6, 15);
    let _pin = pin_clock(secs_d);
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(number(&reopened, 0, 3), day_d, "open must refresh TODAY()");
    assert_eq!(number(&reopened, 2, 3), day_d + 30.0);
}

#[test]
fn catches_the_product_clock_being_a_fixed_time_when_nothing_is_pinned() {
    // Catches: TODAY()/NOW() reading a built-in time when no harness pinned one: unpinned, NOW() is within a
    // minute of the system clock.
    let (mut s, _) = session();
    enter(&mut s, 0, 3, "=NOW()");
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let want = 25_569.0 + unix / 86_400.0;
    assert!(
        (number(&s, 0, 3) - want).abs() < 60.0 / 86_400.0,
        "NOW() = {}, the system clock is {want}",
        number(&s, 0, 3)
    );
}

#[test]
fn catches_date_formulas_keeping_general_and_a_chosen_format_being_overwritten() {
    // Catches: `=TODAY()+30` / `=DATE(..)` / `=NOW()` on a General cell showing a serial; the format Excel
    // gives (Short Date, numFmtId 14; `m/d/yyyy h:mm`, 22) missing from the saved file; the auto-format
    // replacing a format the user chose; a number result (`=TODAY()-DATE(..)`) taking a date format; and the
    // entry's format surviving an undo of the entry.
    let (secs, _) = secs_of("3/12/2026", 10, 0);
    let _pin = pin_clock(secs);
    let (mut s, bytes) = session();
    enter(&mut s, 0, 3, "=TODAY()+30");
    enter(&mut s, 1, 3, "=NOW()");
    enter(&mut s, 2, 3, "=DATE(2026,3,12)");
    enter(&mut s, 3, 3, "=TODAY()-DATE(2026,1,1)");
    assert_eq!(format_of(&s, 0, 3), "m/d/yyyy");
    assert_eq!(format_of(&s, 1, 3), "m/d/yyyy h:mm");
    assert_eq!(format_of(&s, 2, 3), "m/d/yyyy");
    assert_eq!(format_of(&s, 3, 3), "General", "a day count is not a date");

    // A cell with a format of its own keeps it.
    s.apply_raw(
        "applyStyle",
        json!({"sheet":0,"range":"F1","patch":{"numFmt":"0.00"}}),
    )
    .expect("format");
    enter(&mut s, 0, 5, "=TODAY()");
    assert_eq!(format_of(&s, 0, 5), "0.00");

    // Saved: built-in ids 14 and 22.
    let saved = s.save_settled(&bytes).expect("save");
    let styles = common::part(&saved, "xl/styles.xml");
    assert!(styles.contains("numFmtId=\"14\""), "{styles}");
    assert!(styles.contains("numFmtId=\"22\""), "{styles}");
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(format_of(&reopened, 0, 3), "m/d/yyyy");
    assert_eq!(format_of(&reopened, 1, 3), "m/d/yyyy h:mm");

    // The format is part of the entry's undo step.
    let target = SelectionTarget::cell(0, 0, 0);
    s.dispatch_chrome("edit.undo", &target).expect("undo");
    s.dispatch_chrome("edit.undo", &target).expect("undo");
    assert_eq!(s.input_text(0, 0, 5), "");
    assert_eq!(format_of(&s, 0, 5), "General");
    let (mut s, _) = session();
    enter(&mut s, 0, 3, "=TODAY()+1");
    s.dispatch_chrome("edit.undo", &target).expect("undo");
    assert_eq!(s.input_text(0, 0, 3), "");
    assert_eq!(
        format_of(&s, 0, 3),
        "General",
        "undo must take the date format back with the formula"
    );
}

#[test]
fn catches_an_iso_date_kept_as_typed_instead_of_a_short_date() {
    // Catches: `2026-03-12` shown as typed (format yyyy-mm-dd) or stored as text: Excel (en-US) stores the
    // serial and shows a short date, and `2026-03-12 14:30` as `m/d/yyyy h:mm`.
    let (mut s, bytes) = session();
    enter(&mut s, 0, 3, "2026-03-12");
    enter(&mut s, 1, 3, "2026-03-12 14:30");
    enter(&mut s, 2, 3, "2026/3/12");
    let (_, serial) = secs_of("3/12/2026", 0, 0);
    assert_eq!(number(&s, 0, 3), serial);
    assert!((number(&s, 1, 3) - (serial + 14.5 / 24.0)).abs() < 1e-9);
    assert_eq!(number(&s, 2, 3), serial);
    assert_eq!(format_of(&s, 0, 3), "m/d/yyyy");
    assert_eq!(format_of(&s, 1, 3), "m/d/yyyy h:mm");
    assert_eq!(format_of(&s, 2, 3), "m/d/yyyy");

    // A cell already formatted keeps its format, as for every typed date.
    s.apply_raw(
        "applyStyle",
        json!({"sheet":0,"range":"G1","patch":{"numFmt":"0.00"}}),
    )
    .expect("format");
    enter(&mut s, 0, 6, "2026-03-12");
    assert_eq!(format_of(&s, 0, 6), "0.00");

    let saved = s.save_settled(&bytes).expect("save");
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(number(&reopened, 0, 3), serial);
    assert_eq!(format_of(&reopened, 0, 3), "m/d/yyyy");
}
