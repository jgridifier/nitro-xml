// SPDX-License-Identifier: MIT
//! `NOW` and `TODAY` read the clock the product runs on, a date result gets the date format Excel gives it,
//! and a typed year-first date is a date (#1258).
#![cfg(not(target_arch = "wasm32"))]

mod common;

use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget, SessionCalculator, WarmProgress};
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

#[test]
fn catches_a_stored_today_keeping_the_day_the_file_was_saved_on_when_it_is_opened() {
    // Catches: open-time calculation leaving a formula that has a cached value alone, so `=TODAY()` opened a
    // day (or a month) after the save still shows the old date; only a file that asks for `fullCalcOnLoad`
    // was recalculated, and Excel recalculates volatile formulas on every open.
    let (mut s, bytes) = session();
    let (secs_a, day_a) = secs_of("5/17/2031", 8, 30);
    let pin = pin_clock(secs_a);
    enter(&mut s, 0, 3, "=TODAY()");
    enter(&mut s, 1, 3, "=A1+1");
    let saved = s.save_settled(&bytes).expect("save");
    drop(pin);

    let mut host = XlsxHost::open(&saved).expect("open");
    // The file as most writers leave it: no request to recalculate on load.
    host.workbook.full_calc_on_load = None;
    let stored = |host: &XlsxHost, row: u32| match host
        .sheet(0)
        .unwrap()
        .cells
        .iter()
        .find(|c| c.row == row && c.col == 3)
    {
        Some(cell) => cell.value.clone(),
        None => panic!("no cell at row {row}"),
    };
    assert!(
        matches!(stored(&host, 0), DumpCellValue::Number(n) if n == day_a),
        "the saved value is the saved day"
    );

    let (secs_b, day_b) = secs_of("5/20/2031", 7, 0);
    let _pin = pin_clock(secs_b);
    let mut calc = SessionCalculator::from_host(&host);
    calc.calculate_on_open(&mut host);
    assert!(
        matches!(stored(&host, 0), DumpCellValue::Number(n) if n == day_b),
        "TODAY() on open must be the day it is opened, got {:?}",
        stored(&host, 0)
    );
    assert!(
        !host.is_dirty(),
        "open-time calculation is not an edit: an unedited save stays the original file"
    );
}

/// Sheet1 `A1 =TODAY()`, `B1 =A1+1`; Sheet2 `A1 =Sheet1!B1`, `B1 =Doubled` (a name for `Sheet1!$B$1*2`). Every
/// cached value is from a day long past, and nothing asks for `fullCalcOnLoad`. `active` is the sheet shown first.
fn stale_book(active: usize) -> Vec<u8> {
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    let ns = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let sheet = |cells: &str| {
        format!(
            "{head}<worksheet {ns}><sheetData><row r=\"1\">{cells}</row></sheetData></worksheet>"
        )
    };
    let parts = [
        ("[Content_Types].xml", format!("{head}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>")),
        ("_rels/.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("{head}<workbook {ns} xmlns:r=\"{rel}\"><bookViews><workbookView activeTab=\"{active}\"/></bookViews><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Sheet2\" sheetId=\"2\" r:id=\"rId2\"/></sheets><definedNames><definedName name=\"Doubled\">Sheet1!$B$1*2</definedName></definedNames></workbook>")),
        ("xl/_rels/workbook.xml.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>")),
        ("xl/worksheets/sheet1.xml", sheet("<c r=\"A1\"><f>TODAY()</f><v>100</v></c><c r=\"B1\"><f>A1+1</f><v>101</v></c>")),
        ("xl/worksheets/sheet2.xml", sheet("<c r=\"A1\"><f>Sheet1!B1</f><v>101</v></c><c r=\"B1\"><f>Doubled</f><v>202</v></c>")),
    ];
    common::zip(&parts)
}

#[test]
fn catches_cells_reading_a_clock_cell_keeping_the_value_saved_with_the_file_on_open() {
    // Catches: open-time calculation replacing only the cell that calls TODAY(), so `=A1+1` beside it, `=Sheet1!B1`
    // on another sheet and `=Doubled` (a name over that cell) opened showing the day the file was saved while A1
    // showed today; Excel recalculates everything that reads a volatile cell. Also with the clock cell on a
    // sheet that is not the one shown first, an edit made before the background build of the engine is done,
    // and the values still being the cached ones when the session opens (no engine run on the way to the first
    // paint or the first scroll; they are replaced when the background build of the engine is done).
    let (secs, today) = secs_of("5/20/2031", 7, 0);
    let _pin = pin_clock(secs);
    let expected = [
        (0, 0, 0, today),
        (0, 0, 1, today + 1.0),
        (1, 0, 0, today + 1.0),
        (1, 0, 1, (today + 1.0) * 2.0),
    ];
    // What the file holds for those cells.
    let cached = [
        (0, 0, 0, 100.0),
        (0, 0, 1, 101.0),
        (1, 0, 0, 101.0),
        (1, 0, 1, 202.0),
    ];
    let shown = |editor: &EditorSession, sheet: usize, row: u32, col: u32| {
        editor
            .host()
            .sheet(sheet as u32)
            .expect("sheet")
            .cells
            .iter()
            .find(|c| c.row == row && c.col == col)
            .map(|c| c.value.clone())
    };
    // Whether the edit comes before the background build of the engine is done.
    for (active, edit_first) in [(0, false), (1, false), (0, true)] {
        let bytes = stale_book(active);
        let host = XlsxHost::open(&bytes).expect("open");
        let mut editor = EditorSession::from_host_clock_later(host);
        // The first paint is the cached values: no calculation is on its path.
        for (sheet, row, col, was) in cached {
            assert_eq!(
                shown(&editor, sheet, row, col),
                Some(DumpCellValue::Number(was)),
                "the open of sheet {sheet} cell ({row},{col}) is the cached value"
            );
        }
        if edit_first {
            // An edit before the build is done builds the engine itself and calculates with it.
            enter(&mut editor, 4, 4, "5");
        } else {
            // The background build, a few milliseconds at a time, ends with the values to paint again.
            let mut last = WarmProgress::Working(0);
            let mut slices = 0;
            while matches!(last, WarmProgress::Working(_)) {
                last = editor.warm_calc(std::time::Duration::from_millis(1));
                slices += 1;
                assert!(slices < 100_000, "the build does not finish");
            }
            assert_eq!(
                last,
                WarmProgress::Applied,
                "the workbook calls TODAY(), so the grid is to be painted again"
            );
        }
        for (sheet, row, col, want) in expected {
            assert_eq!(
                shown(&editor, sheet, row, col),
                Some(DumpCellValue::Number(want)),
                "editor, sheet {sheet} cell ({row},{col}), first sheet {active}, edit first {edit_first}"
            );
        }
        if !edit_first {
            assert!(
                !editor.host().is_dirty(),
                "the open-time calculation is not an edit: an unedited save stays the original file"
            );
        }
    }
}
