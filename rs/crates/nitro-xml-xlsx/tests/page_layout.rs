// SPDX-License-Identifier: MIT
//! The Page Layout tab through a real edit session: the saved XML of each op, undo, print area and titles as sheet-scoped
//! names, and every refusal.
mod common;

use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, SelectionTarget};
use nitro_xml_xlsx::page_layout::chrome_state;
use serde_json::{json, Value};

const HEAD: &str = r#"<sheetPr codeName="S1"><tabColor rgb="FF00FF00"/></sheetPr>"#;
const TAIL: &str = concat!(
    r#"<printOptions horizontalCentered="1"/>"#,
    r#"<pageMargins left="0.5" right="0.5" top="0.5" bottom="0.5" header="0.2" footer="0.2"/>"#,
    r#"<pageSetup paperSize="1" horizontalDpi="600" xr:uid="{Q}"/>"#,
    r#"<headerFooter><oddHeader>&amp;CHi</oddHeader></headerFooter>"#,
);

fn book() -> Vec<u8> {
    common::workbook_with_head(HEAD, TAIL, "")
}

fn at(sheet: u32, range: &str) -> SelectionTarget {
    let mut t = SelectionTarget::cell(sheet, 0, 0);
    t.range = range.to_owned();
    t
}

fn run(s: &mut EditorSession, id: &str) {
    let r = s
        .dispatch_chrome(id, &at(0, "A1"))
        .unwrap_or_else(|e| panic!("{id}: {e}"));
    assert!(matches!(r, ChromeEffect::Applied { .. }), "{id}: {r:?}");
}

fn refusal(s: &mut EditorSession, id: &str, target: &SelectionTarget) -> String {
    let before = s.host().is_dirty();
    let err = s.dispatch_chrome(id, target).unwrap_err().to_string();
    assert_eq!(
        s.host().is_dirty(),
        before,
        "{id} changed the document: {err}"
    );
    err
}

fn sheet(bytes: &[u8], n: u32) -> String {
    common::part(bytes, &format!("xl/worksheets/sheet{n}.xml"))
}

fn state(s: &EditorSession, index: usize) -> Value {
    let host = s.host();
    let json = chrome_state(
        &host.sheets[index],
        &host.workbook.defined_names,
        index as u32,
    );
    serde_json::from_str(&json).unwrap()
}

#[test]
fn each_setting_writes_in_schema_order_and_keeps_what_it_does_not_own() {
    // Catches: an edit rebuilding the print elements from the attributes it knows (losing horizontalDpi, xr:uid or
    // centering), a new pageSetUpPr put before tabColor, or an element written out of CT_Worksheet order.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    for id in [
        "page.orientation:landscape",
        "page.size:9",
        "page.margins:narrow",
        "page.gridlines-print",
        "page.fit-width:1",
    ] {
        run(&mut s, id);
    }
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(
        xml.contains(r#"<sheetPr codeName="S1"><tabColor rgb="FF00FF00"/><pageSetUpPr fitToPage="1"/></sheetPr>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<printOptions horizontalCentered="1" gridLines="1"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<pageMargins left="0.25" right="0.25" top="0.75" bottom="0.75" header="0.3" footer="0.3"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<pageSetup paperSize="9" horizontalDpi="600" xr:uid="{Q}" orientation="landscape" fitToHeight="0"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains("<headerFooter><oddHeader>&amp;CHi</oddHeader></headerFooter>"),
        "{xml}"
    );
    let order: Vec<usize> = [
        "<sheetData",
        "<printOptions",
        "<pageMargins",
        "<pageSetup",
        "<headerFooter",
    ]
    .iter()
    .map(|tag| xml.find(tag).unwrap_or_else(|| panic!("no {tag}")))
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}\n{xml}");
}

#[test]
fn elements_a_sheet_lacked_are_created_in_place() {
    // Catches: a sheet with no print setup at all getting its pageSetup before sheetData, a pageMargins without the
    // header and footer the schema requires, or a sheetPr that is not made for pageSetUpPr.
    let bytes = common::workbook_with_head("", "", "");
    let mut s = EditorSession::open(&bytes).unwrap();
    for id in [
        "page.margins:wide",
        "page.size:8",
        "page.headings-print",
        "page.fit-height:2",
    ] {
        run(&mut s, id);
    }
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(
        xml.contains(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="#),
        "a dirty sheet is regenerated: {xml}"
    );
    let body = &xml[xml.find("<sheetPr>").expect("sheetPr")..];
    assert!(
        body.starts_with(r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"</sheetData><printOptions headings="1"/><pageMargins left="1" right="1" top="1" bottom="1" header="0.5" footer="0.5"/><pageSetup paperSize="8" fitToWidth="0" fitToHeight="2"/>"#),
        "{xml}"
    );
}

#[test]
fn an_untouched_sheet_is_copied_byte_for_byte() {
    // Catches: a print area edit (a workbook part change) or an edit of one sheet re-serialising a sheet it did not
    // touch, losing whatever the model does not carry.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    s.dispatch_chrome("page.print-area-set", &at(1, "B2:D5"))
        .unwrap();
    let saved = s.save(&bytes).unwrap();
    for n in [1, 2] {
        assert_eq!(sheet(&saved, n), sheet(&bytes, n), "sheet{n}");
    }
    let mut s = EditorSession::open(&bytes).unwrap();
    s.dispatch_chrome("page.orientation:landscape", &at(1, "A1"))
        .unwrap();
    let saved = s.save(&bytes).unwrap();
    assert_eq!(
        sheet(&saved, 1),
        sheet(&bytes, 1),
        "the other sheet is not rewritten"
    );
    assert!(sheet(&saved, 2).contains(r#"<pageSetup orientation="landscape"/>"#));
    // Nothing edited: the file comes back as it was.
    let s = EditorSession::open(&bytes).unwrap();
    assert!(!s.host().is_dirty());
}

#[test]
fn undo_and_redo_are_one_step_each_and_restore_the_source_bytes() {
    // Catches: a Page Layout edit that Undo leaves in the model or the dirty set (the sheet is then rewritten for
    // nothing), an edit that takes two undo steps, or a Redo that loses the setting.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    run(&mut s, "page.orientation:landscape");
    run(&mut s, "page.scale:80");
    run(&mut s, "edit.undo");
    assert_eq!(state(&s, 0)["o"], "l", "one undo only reverts the scale");
    assert_eq!(state(&s, 0)["s"], 100);
    run(&mut s, "edit.undo");
    assert_eq!(state(&s, 0)["o"], "p");
    assert!(!s.host().is_dirty());
    assert_eq!(sheet(&s.save(&bytes).unwrap(), 1), sheet(&bytes, 1));
    run(&mut s, "edit.redo");
    assert_eq!(state(&s, 0)["o"], "l");
    assert!(sheet(&s.save(&bytes).unwrap(), 1).contains(r#"orientation="landscape""#));

    // A print area is a workbook change: undo takes the name back out.
    s.dispatch_chrome("page.print-area-set", &at(0, "A1:B2"))
        .unwrap();
    assert_eq!(state(&s, 0)["pa"], true);
    run(&mut s, "edit.undo");
    assert_eq!(state(&s, 0)["pa"], false);
    assert!(!common::part(&s.save(&bytes).unwrap(), "xl/workbook.xml").contains("Print_Area"));
}

#[test]
fn scale_and_fit_to_page_exclude_each_other() {
    // Catches: Scale written while fitToPage stays on (Excel then ignores the scale), a fit that leaves a stale scale
    // in force, and both-Automatic leaving fit to page on.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    run(&mut s, "page.fit-width:1");
    run(&mut s, "page.fit-height:2");
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(xml.contains(r#"<pageSetUpPr fitToPage="1"/>"#), "{xml}");
    assert!(
        xml.contains(r#"fitToHeight="2""#) && !xml.contains("fitToWidth"),
        "{xml}"
    );
    assert_eq!(
        (state(&s, 0)["fw"].clone(), state(&s, 0)["fh"].clone()),
        (json!(1), json!(2))
    );

    run(&mut s, "page.scale:75");
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(
        !xml.contains("pageSetUpPr") && !xml.contains("fitToPage"),
        "{xml}"
    );
    assert!(xml.contains(r#"scale="75""#), "{xml}");
    assert_eq!(
        (state(&s, 0)["fw"].clone(), state(&s, 0)["s"].clone()),
        (json!(0), json!(75))
    );

    run(&mut s, "page.fit-width:1");
    run(&mut s, "page.fit-width:0");
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(
        !xml.contains("fitToPage"),
        "both Automatic means no fit: {xml}"
    );
    assert!(
        xml.contains(r#"<sheetPr codeName="S1"><tabColor rgb="FF00FF00"/></sheetPr>"#),
        "{xml}"
    );
    assert_eq!(state(&s, 0)["fh"], 0);
}

#[test]
fn print_area_and_titles_are_sheet_scoped_names_that_replace_and_clear() {
    // Catches: a name without localSheetId (it would apply to every sheet), an unquoted `My Sheet` in the reference, a
    // second name added instead of the first replaced, print titles dropping the columns already repeated, and a print
    // area the save dropped when another name made the workbook part be rebuilt.
    let names = concat!(
        r#"<definedName name="_xlnm.Print_Area" localSheetId="0">Sheet1!$A$1:$B$2</definedName>"#,
        r#"<definedName name="_xlnm.Print_Titles" localSheetId="1">'My Sheet'!$A:$A,'My Sheet'!$1:$1</definedName>"#,
    );
    let bytes = common::workbook_with_head("", "", names);
    let book_xml = |s: &EditorSession| common::part(&s.save(&bytes).unwrap(), "xl/workbook.xml");
    let mut s = EditorSession::open(&bytes).unwrap();
    s.dispatch_chrome("page.print-area-set", &at(1, "B2:D5"))
        .unwrap();
    s.dispatch_chrome("page.print-area-set", &at(1, "A1:C3"))
        .unwrap();
    s.dispatch_chrome("page.print-titles:$2:$3", &at(1, "A1"))
        .unwrap();
    let xml = book_xml(&s);
    assert_eq!(xml.matches("Print_Area").count(), 2, "{xml}");
    assert!(
        xml.contains(r#"<definedName name="_xlnm.Print_Area" localSheetId="1">'My Sheet'!$A$1:$C$3</definedName>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<definedName name="_xlnm.Print_Titles" localSheetId="1">'My Sheet'!$A:$A,'My Sheet'!$2:$3</definedName>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"localSheetId="0">Sheet1!$A$1:$B$2</definedName>"#),
        "the other sheet's print area survives a rebuilt workbook part: {xml}"
    );
    assert_eq!(state(&s, 1)["pt"], "$2:$3");

    s.dispatch_chrome("page.print-titles:", &at(1, "A1"))
        .unwrap();
    s.dispatch_chrome("page.print-area-clear", &at(1, "A1"))
        .unwrap();
    let xml = book_xml(&s);
    assert!(
        xml.contains(r#"'My Sheet'!$A:$A</definedName>"#) && !xml.contains("$2:$3"),
        "{xml}"
    );
    assert!(!xml.contains("'My Sheet'!$A$1:$C$3"), "{xml}");
    // Nothing to clear: no command, so no empty undo step.
    let r = s
        .dispatch_chrome("page.print-area-clear", &at(1, "A1"))
        .unwrap();
    assert!(matches!(r, ChromeEffect::Unmapped), "{r:?}");
}

#[test]
fn a_whole_row_selection_is_a_whole_row_print_area() {
    // Catches: whole rows written as A1:XFD3 (Excel shows that as a cell range, not as rows) and a single cell written
    // with a range colon.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    s.dispatch_chrome("page.print-area-set", &at(0, "2:3"))
        .unwrap();
    assert!(common::part(&s.save(&bytes).unwrap(), "xl/workbook.xml").contains("Sheet1!$2:$3<"));
    s.dispatch_chrome("page.print-area-set", &at(0, "C4"))
        .unwrap();
    assert!(common::part(&s.save(&bytes).unwrap(), "xl/workbook.xml").contains("Sheet1!$C$4<"));
}

#[test]
fn every_refusal_names_its_code_and_changes_nothing() {
    // Catches: a bad value written to the file, swallowed, or defaulted (scale 400 clamped, an unknown paper size
    // turned into Letter, print titles that are columns accepted as rows).
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    let cell = at(0, "A1");
    for (id, code) in [
        ("page.scale:9", "page_scale_invalid"),
        ("page.scale:401", "page_scale_invalid"),
        ("page.scale:lots", "page_scale_invalid"),
        ("page.size:2", "page_size_invalid"),
        ("page.size:A4", "page_size_invalid"),
        ("page.orientation:sideways", "page_orientation_invalid"),
        ("page.margins:huge", "page_margins_invalid"),
        ("page.fit-width:40000", "page_fit_invalid"),
        ("page.fit-height:-1", "page_fit_invalid"),
        ("page.print-titles:A1:B2", "print_titles_invalid"),
        ("page.print-titles:A:B", "print_titles_invalid"),
        ("page.print-titles:0:1", "print_titles_invalid"),
        ("page.print-titles:1:2000000", "print_titles_invalid"),
        ("page.print-titles:Other!1:2", "print_titles_invalid"),
        ("page.nonsense", "page_layout_invalid"),
    ] {
        let err = refusal(&mut s, id, &cell);
        assert!(err.contains(&format!("{code}: ")), "{id}: {err}");
    }
    let mut many = at(0, "A1:B2");
    many.extra_ranges = vec!["D4:E5".into()];
    assert!(refusal(&mut s, "page.print-area-set", &many).contains("print_area_invalid: "));
    // The op itself: unknown keys, no keys, and scale with fit are refused too.
    for args in [
        json!({"sheet": 0}),
        json!({"sheet": 0, "colour": "red"}),
        json!({"sheet": 0, "scale": 90, "fitWidth": 1}),
        json!({"sheet": 0, "gridLinesPrint": "yes"}),
        json!({"sheet": 7, "scale": 90}),
    ] {
        let err = s
            .apply_raw("setPageLayout", args.clone())
            .unwrap_err()
            .to_string();
        assert!(err.contains("page_"), "{args}: {err}");
    }
    for (op, args) in [
        ("setPrintArea", json!({"sheet": 0, "range": "A1,C3"})),
        ("setPrintArea", json!({"sheet": 0, "range": 5})),
        ("setPrintTitles", json!({"sheet": 0, "rows": "B2"})),
    ] {
        assert!(s.apply_raw(op, args).is_err());
    }
    assert!(!s.host().is_dirty());
    assert_eq!(sheet(&s.save(&bytes).unwrap(), 1), sheet(&bytes, 1));
}

#[test]
fn a_value_the_file_got_wrong_is_reported_not_replaced() {
    // Catches: a malformed fitToHeight read as 0 and then rewritten, so an edit silently repairs the file the host
    // wrote, and the Page Layout state showing a made-up default.
    let tail = r#"<pageSetup fitToHeight="two" scale="x"/>"#;
    let bytes = common::workbook_with_head(
        r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>"#,
        tail,
        "",
    );
    let mut s = EditorSession::open(&bytes).unwrap();
    assert_eq!(state(&s, 0)["fh"], Value::Null);
    assert_eq!(state(&s, 0)["s"], Value::Null);
    let err = refusal(&mut s, "page.fit-width:1", &at(0, "A1"));
    assert!(err.contains("page_layout_unreadable: "), "{err}");
    // A setting that does not need the bad value still works.
    run(&mut s, "page.orientation:landscape");
    let xml = sheet(&s.save(&bytes).unwrap(), 1);
    assert!(
        xml.contains(r#"fitToHeight="two" scale="x" orientation="landscape""#),
        "{xml}"
    );
}

#[test]
fn the_controls_read_the_sheets_own_state() {
    // Catches: a control showing the first sheet's setup on every sheet, a custom margin read as Normal, and Letter
    // assumed when the file names another paper.
    let tail = concat!(
        r#"<pageMargins left="0.4" right="0.4" top="0.9" bottom="0.9" header="0.3" footer="0.3"/>"#,
        r#"<pageSetup paperSize="5" orientation="landscape" scale="60"/>"#,
    );
    let bytes = common::workbook_with_head("", tail, "");
    let s = EditorSession::open(&bytes).unwrap();
    let first = state(&s, 0);
    assert_eq!(
        (first["o"].clone(), first["p"].clone(), first["s"].clone()),
        (json!("l"), json!(5), json!(60))
    );
    assert_eq!(first["m"], "custom");
    assert_eq!(first["mv"], json!([0.4, 0.4, 0.9, 0.9]));
    let second = state(&s, 1);
    assert_eq!(
        (
            second["o"].clone(),
            second["p"].clone(),
            second["m"].clone()
        ),
        (json!("p"), json!(1), json!("normal"))
    );
    assert_eq!(
        (second["fw"].clone(), second["gp"].clone()),
        (json!(0), json!(false))
    );
}

#[test]
fn every_id_the_ribbon_sends_is_a_command_the_engine_runs() {
    // Catches: a ribbon control wired to an id `page_op` does not read (a button that looks live and is refused), or a
    // value menu entry whose number the op rejects.
    let bytes = book();
    let mut s = EditorSession::open(&bytes).unwrap();
    for id in nitro_xml_xlsx::editor::PAGE_LAYOUT_COMMANDS {
        let id = if *id == "page.scale" {
            "page.scale:80"
        } else {
            id
        };
        if id == "page.print-titles-dialog" {
            // The frame's own dialog: the engine refuses it by name rather than running something else.
            assert!(refusal(&mut s, id, &at(0, "A1")).contains("page_layout_invalid"));
        } else {
            s.dispatch_chrome(id, &at(0, "A1"))
                .unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }
}

fn tall_book(rows: u32) -> Vec<u8> {
    let data: String = (1..=rows)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#))
        .collect();
    common::workbook_with_rows(&data, "")
}

#[test]
fn fit_to_page_shrinks_the_printout_to_the_pages_asked_for() {
    // Catches: fit to page ignored by the print (a 3-page sheet printing as 3 pages at 100 %), a fit that enlarges, and
    // Scale not shrinking the pages.
    use nitro_xml_xlsx::print::plan_sheet;
    let bytes = tall_book(120);
    let mut s = EditorSession::open(&bytes).unwrap();
    let pages = |s: &EditorSession| {
        let h = s.host();
        plan_sheet(&h.workbook, 0, &h.sheets[0]).unwrap()
    };
    let plain = pages(&s);
    assert!(plain.pages.len() >= 3, "{}", plain.pages.len());
    assert_eq!(plain.setup.scale, 100.0);

    run(&mut s, "page.fit-height:1");
    let one = pages(&s);
    assert_eq!(one.pages.len(), 1);
    assert!(
        one.setup.scale < 100.0 && one.setup.scale >= 10.0,
        "{}",
        one.setup.scale
    );
    run(&mut s, "page.fit-height:2");
    let two = pages(&s);
    assert_eq!(two.pages.len(), 2);
    assert!(two.setup.scale > one.setup.scale);

    run(&mut s, "page.scale:50");
    let half = pages(&s);
    assert_eq!(half.setup.scale, 50.0);
    assert!(half.pages.len() < plain.pages.len());

    run(&mut s, "page.fit-height:0");
    run(&mut s, "page.size:5");
    run(&mut s, "page.orientation:landscape");
    let legal = pages(&s);
    assert_eq!(
        (legal.page_width, legal.page_height),
        (14.0 * 96.0, 8.5 * 96.0)
    );
}

#[test]
fn the_dialogs_rows_and_columns_are_one_undo_step_in_excels_form() {
    // Catches: setting Columns to repeat at left wiping the rows (or the reverse), the two fields written as two names or
    // in the order Excel does not use, one field's refusal leaving the other applied, and the unreadable-name warning
    // missing from the tab's state.
    let bytes = common::workbook_with_head("", "", "");
    let mut s = EditorSession::open(&bytes).unwrap();
    let book = |s: &EditorSession| common::part(&s.save(&bytes).unwrap(), "xl/workbook.xml");
    run(
        &mut s,
        r#"page.print-titles-set:{"rows":"$1:$2","cols":"$A:$A"}"#,
    );
    assert!(
        book(&s).contains(r#"localSheetId="0">Sheet1!$A:$A,Sheet1!$1:$2</definedName>"#),
        "{}",
        book(&s)
    );
    let shown = state(&s, 0);
    assert_eq!(
        (shown["pt"].clone(), shown["pc"].clone()),
        (json!("$1:$2"), json!("$A:$A"))
    );
    // Rows only keeps the columns; an empty field clears just that field.
    run(&mut s, "page.print-titles:3:4");
    assert!(
        book(&s).contains("Sheet1!$A:$A,Sheet1!$3:$4<"),
        "{}",
        book(&s)
    );
    run(&mut s, r#"page.print-titles-set:{"rows":"3:4","cols":""}"#);
    assert!(book(&s).contains(">Sheet1!$3:$4<"), "{}", book(&s));
    // A bad columns field refuses the whole command: the valid rows beside it are not applied.
    let err = refusal(
        &mut s,
        r#"page.print-titles-set:{"rows":"1:1","cols":"1:2"}"#,
        &at(0, "A1"),
    );
    assert!(
        err.contains("print_titles_invalid: ") && err.contains("columns"),
        "{err}"
    );
    assert!(book(&s).contains(">Sheet1!$3:$4<"), "{}", book(&s));
    run(&mut s, r#"page.print-titles-set:{"rows":"","cols":""}"#);
    assert!(!book(&s).contains("Print_Titles"), "{}", book(&s));
    run(&mut s, "edit.undo");
    assert!(
        book(&s).contains(">Sheet1!$3:$4<"),
        "one step back: {}",
        book(&s)
    );
}

#[test]
fn a_print_titles_name_that_cannot_be_read_is_refused_on_print_and_the_file_is_left_alone() {
    // Catches: a malformed name printed as if the sheet had no titles (the person never learns why they are missing), and
    // a refusal that rewrites the name.
    use nitro_xml_xlsx::print::plan_sheet;
    let names =
        r#"<definedName name="_xlnm.Print_Titles" localSheetId="0">Sheet1!$A$1:$B$2</definedName>"#;
    let bytes = common::workbook_with_head("", "", names);
    let s = EditorSession::open(&bytes).unwrap();
    let h = s.host();
    let err = plan_sheet(&h.workbook, 0, &h.sheets[0]).unwrap_err();
    assert_eq!(err.code, "print_titles_invalid");
    assert!(err.message.contains("Sheet1"), "{}", err.message);
    assert!(state(&s, 0)["pe"].is_string());
    let saved = s.save(&bytes).unwrap();
    assert_eq!(
        common::part(&saved, "xl/workbook.xml"),
        common::part(&bytes, "xl/workbook.xml"),
        "nothing was edited, nothing is rewritten"
    );
}

#[test]
fn print_titles_excel_wrote_reach_the_plan() {
    // Catches: the plan reading only the rows form (columns-only or both ignored), or a quoted sheet name not matching.
    use nitro_xml_xlsx::print::plan_sheet;
    for (formula, rows, cols) in [
        ("Sheet1!$1:$2", Some((0, 1)), None),
        ("Sheet1!$C:$D", None, Some((2, 3))),
        ("Sheet1!$C:$D,Sheet1!$1:$2", Some((0, 1)), Some((2, 3))),
    ] {
        let names = format!(
            r#"<definedName name="_xlnm.Print_Titles" localSheetId="0">{formula}</definedName>"#
        );
        let bytes = common::workbook_with_head("", "", &names);
        let s = EditorSession::open(&bytes).unwrap();
        let h = s.host();
        let plan = plan_sheet(&h.workbook, 0, &h.sheets[0]).unwrap();
        assert_eq!(
            (plan.setup.titles.rows, plan.setup.titles.cols),
            (rows, cols),
            "{formula}"
        );
    }
}
