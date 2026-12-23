// SPDX-License-Identifier: MIT
//! Slicers (#1466): made, pressed, moved, undone, and in the saved file.
use nitro_xml_opc::edit::{EditHost, EditScope};
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::edit::slicers::{buttons, SLICER_ID};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DrawingObject;
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use serde_json::{json, Value};

const PLAIN: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");

/// A table of six orders at AE1:AG7 of the first sheet, with a SUBTOTAL beside it.
fn orders() -> EditorSession {
    let mut s = EditorSession::open(PLAIN).expect("open");
    let rows = [
        ["Region", "Rep", "Amount"],
        ["East", "Ann", "10"],
        ["West", "Bob", "20"],
        ["East", "Cal", "30"],
        ["", "Ann", "40"],
        ["North", "Bob", "50"],
        ["West", "Ann", "60"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            if !text.is_empty() {
                run(
                    &mut s,
                    "setCellInput",
                    json!({ "sheet": 0, "row": r, "col": 30 + c, "text": text }),
                );
            }
        }
    }
    run(
        &mut s,
        "createTable",
        json!({ "sheet": 0, "row": 0, "col": 30, "range": "AE1:AG7", "headers": true }),
    );
    run(
        &mut s,
        "setCellInput",
        json!({ "sheet": 0, "row": 9, "col": 30, "text": "=SUBTOTAL(109,AG2:AG7)" }),
    );
    s
}

fn run(s: &mut EditorSession, id: &str, args: Value) {
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn refusal(s: &mut EditorSession, id: &str, args: Value) -> String {
    s.apply_raw(id, args).expect_err(id).to_string()
}

fn step(s: &mut EditorSession, back: bool) {
    let id = if back { "edit.undo" } else { "edit.redo" };
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect(id);
}

fn insert(s: &mut EditorSession, fields: &[&str]) {
    run(
        s,
        "insertSlicer",
        json!({ "sheet": 0, "row": 1, "col": 30, "fields": fields }),
    );
}

/// The buttons as shown: `*` pressed, `-` with no rows left by the other filters.
fn shown(s: &EditorSession, name: &str) -> String {
    let host = s.host();
    let slicer = host.slicer(name).expect(name);
    let all = buttons(&host.workbook, AllSheetsRef::Dense(&host.sheets), slicer).expect("buttons");
    all.values
        .iter()
        .map(|v| {
            let on = if v.selected { "*" } else { "" };
            let none = if v.data { "" } else { "-" };
            let text = if v.text.is_empty() {
                "(blank)"
            } else {
                &v.text
            };
            format!("{on}{none}{text}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn hidden(s: &EditorSession) -> Vec<u32> {
    let sheet = &s.host().sheets[0];
    (0..12)
        .filter(|r| sheet.row_info.get(r).and_then(|i| i.hidden) == Some(true))
        .collect()
}

fn total(s: &EditorSession) -> String {
    let sheet = &s.host().sheets[0];
    let at = sheet.find_cell_pos(9, 30).expect("total");
    sheet.cells[at].value.to_json().to_string()
}

fn drawn(s: &EditorSession) -> Vec<String> {
    let sheets = &s.host().sheets;
    sheets
        .iter()
        .flat_map(|sh| &sh.drawings)
        .filter_map(|d| match d {
            DrawingObject::Slicer(x) => Some(x.name.clone()),
            _ => None,
        })
        .collect()
}

fn text(bytes: &[u8], name: &str) -> String {
    let mut p = Package::open(bytes).expect("package");
    p.text(name)
        .expect("read")
        .unwrap_or_else(|| panic!("no {name}"))
        .to_owned()
}

fn parts(bytes: &[u8]) -> Vec<String> {
    let p = Package::open(bytes).expect("package");
    let mut out: Vec<String> = p
        .part_names()
        .filter(|n| n.contains("licer"))
        .map(str::to_owned)
        .collect();
    out.sort();
    out
}

#[test]
fn pressing_buttons_filters_the_table_and_undo_brings_the_rows_back() {
    // Catches: a slicer that hides the wrong rows, disagrees with the column's own filter button, leaves SUBTOTAL at the
    // old rows or drops the values another slicer hides, and an undo that leaves rows hidden.
    let mut s = orders();
    insert(&mut s, &["Region", "Rep"]);
    assert_eq!(shown(&s, "Region"), "*East *North *West *(blank)");
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["East", ""] }),
    );
    assert_eq!(hidden(&s), [2, 5, 6]);
    assert_eq!(total(&s), "\"__NUM__:80\"");
    assert_eq!(shown(&s, "Region"), "*East North West *(blank)");
    // Bob only sold in the regions that are filtered out: dimmed, and last.
    assert_eq!(shown(&s, "Rep"), "*Ann *Cal *-Bob");
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Rep", "items": ["Ann"] }),
    );
    assert_eq!(hidden(&s), [2, 3, 5, 6]);
    step(&mut s, true);
    assert_eq!(hidden(&s), [2, 5, 6]);
    assert_eq!(total(&s), "\"__NUM__:80\"");
    step(&mut s, false);
    assert_eq!(total(&s), "\"__NUM__:50\"");
    // The column's own filter is the same filter.
    run(
        &mut s,
        "applyTableFilter",
        json!({ "sheet": 0, "table": 1, "colId": 1, "clear": true }),
    );
    assert_eq!(shown(&s, "Rep"), "*Ann *Cal *-Bob");
    run(&mut s, "setSlicerItems", json!({ "name": "Region" }));
    assert_eq!(hidden(&s), [0u32; 0]);
    assert_eq!(total(&s), "\"__NUM__:210\"");
    let e = refusal(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["South"] }),
    );
    assert!(e.contains("slicer_invalid"), "{e}");
    let e = refusal(
        &mut s,
        "insertSlicer",
        json!({ "sheet": 0, "row": 20, "col": 0, "fields": ["Region"] }),
    );
    assert!(e.contains("slicer_no_source"), "{e}");
}

#[test]
fn a_slicer_is_saved_the_way_excel_reads_it_and_opens_again() {
    // Catches: a slicer lost on save, listed in one place and not in another (Excel then repairs the file), saved over a
    // shape of its size at the moment rows are hidden, or a second save that adds it twice.
    let mut s = orders();
    insert(&mut s, &["Region", "Rep"]);
    run(
        &mut s,
        "setSlicer",
        json!({ "name": "Rep", "caption": "Sales <rep>", "columns": 2, "style": "SlicerStyleDark3", "descending": true }),
    );
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["East"] }),
    );
    let bytes = s.save(PLAIN).expect("save");
    assert_eq!(
        parts(&bytes),
        [
            "xl/slicerCaches/slicerCache1.xml",
            "xl/slicerCaches/slicerCache2.xml",
            "xl/slicers/slicer1.xml"
        ]
    );
    let book = text(&bytes, "xl/workbook.xml");
    assert_eq!(book.matches("<x14:slicerCache ").count(), 2, "{book}");
    assert!(
        book.contains("<definedName name=\"Slicer_Region\">#N/A</definedName>"),
        "{book}"
    );
    let sheet = text(&bytes, "xl/worksheets/sheet1.xml");
    assert_eq!(sheet.matches("<x14:slicer ").count(), 1, "{sheet}");
    let drawing = text(&bytes, "xl/drawings/drawing1.xml");
    assert_eq!(
        drawing.matches("editAs=\"oneCell\"").count(),
        2,
        "{drawing}"
    );
    let types = text(&bytes, "[Content_Types].xml");
    assert_eq!(types.matches("vnd.ms-excel.slicerCache+xml").count(), 2);

    let mut again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!(drawn(&again), ["Region", "Rep"]);
    assert_eq!(shown(&again, "Region"), "*East North West (blank)");
    assert_eq!(shown(&again, "Rep"), "*Cal *Ann *-Bob");
    let rep = again.host().slicer("Rep").unwrap().clone();
    assert_eq!(
        (rep.caption.as_str(), rep.columns, rep.style.as_deref()),
        ("Sales <rep>", 2, Some("SlicerStyleDark3"))
    );
    let was = s.host().any_chart_box(SLICER_ID + 1);
    assert_eq!(again.host().any_chart_box(SLICER_ID + 1), was);
    // An edit elsewhere leaves every slicer part as it is.
    run(
        &mut again,
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 0, "text": "x" }),
    );
    let second = again.save(&bytes).expect("save again");
    for name in parts(&bytes)
        .iter()
        .map(String::as_str)
        .chain(["xl/drawings/drawing1.xml"])
    {
        assert_eq!(text(&second, name), text(&bytes, name), "{name}");
    }
    // Deleting one takes only its own parts.
    run(&mut again, "deleteSlicer", json!({ "name": "Region" }));
    assert_eq!(hidden(&again), [2, 4, 5, 6], "the filter stays");
    let third = again.save(&second).expect("third");
    assert_eq!(parts(&third).len(), 2, "{:?}", parts(&third));
    let book = text(&third, "xl/workbook.xml");
    assert!(
        !book.contains("Slicer_Region") && book.contains("Slicer_Rep"),
        "{book}"
    );
    assert!(!text(&third, "xl/drawings/drawing1.xml").contains("name=\"Region\""));
    run(&mut again, "deleteSlicer", json!({ "name": "Rep" }));
    let none = again.save(&second).expect("none");
    assert!(parts(&none).is_empty());
    let book = text(&none, "xl/workbook.xml");
    assert!(!book.contains("licer"), "{book}");
    assert!(!text(&none, "xl/worksheets/sheet1.xml").contains("licer"));
}

#[test]
fn a_slicer_keeps_its_size_and_follows_its_cells() {
    // Catches: a slicer squashed by the rows its own filter hides, left behind by inserted columns, and one that stays
    // on the sheet (or in the file) once its table is an ordinary range or its column is deleted.
    let mut s = orders();
    insert(&mut s, &["Region"]);
    let at = |s: &EditorSession| s.host().any_chart_box(SLICER_ID).expect("box");
    let was = at(&s);
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["North"] }),
    );
    assert_eq!(at(&s), was);
    run(
        &mut s,
        "insertColumns",
        json!({ "sheet": 0, "at": 0, "count": 1 }),
    );
    assert_eq!((at(&s).1, at(&s).2, at(&s).3), (was.1, was.2, was.3));
    assert!(at(&s).0 > was.0);
    let saved = EditorSession::open(&s.save(PLAIN).unwrap()).unwrap();
    assert_eq!(at(&saved), at(&s));
    step(&mut s, true);
    assert_eq!(at(&s), was);
    run(
        &mut s,
        "setChartBox",
        json!({ "id": SLICER_ID, "x": 40, "y": 60, "w": 300, "h": 200 }),
    );
    assert_eq!(at(&s), (40, 60, 300, 200));
    step(&mut s, true);
    assert_eq!(at(&s), was);

    let bytes = s.save(PLAIN).unwrap();
    let mut s = EditorSession::open(&bytes).unwrap();
    run(
        &mut s,
        "convertTableToRange",
        json!({ "sheet": 0, "row": 1, "col": 30 }),
    );
    assert!(s.host().chart_part(SLICER_ID).is_none());
    let saved = s.save(&bytes).unwrap();
    assert!(parts(&saved).is_empty(), "{:?}", parts(&saved));
    assert!(!text(&saved, "xl/workbook.xml").contains("licer"));
    step(&mut s, true);
    assert_eq!(shown(&s, "Region"), "East *North West (blank)");
}

// Catches: every edit after a long paste (or a filter that hides many rows) copying each changed cell or row into its undo
// step, which made one keystroke take half a second and megabytes. Undo still has to take the marks back.
#[test]
fn an_undo_step_stays_small_after_a_long_paste() {
    let mut s = EditorSession::open(PLAIN).expect("open");
    let rows: Vec<Value> = (0..5_000)
        .map(|r| {
            let region = if r == 0 {
                "Region"
            } else if r % 50 == 0 {
                "West"
            } else {
                "East"
            };
            json!([
                region,
                if r == 0 {
                    "Units".to_owned()
                } else {
                    r.to_string()
                }
            ])
        })
        .collect();
    run(
        &mut s,
        "setCellBlock",
        json!({ "sheet": 0, "row": 0, "col": 30, "rows": rows }),
    );
    run(
        &mut s,
        "createTable",
        json!({ "sheet": 0, "row": 0, "col": 30, "range": "AE1:AF5000", "headers": true }),
    );
    run(
        &mut s,
        "insertSlicer",
        json!({ "sheet": 0, "row": 0, "col": 30, "fields": ["Region"] }),
    );
    let size = |s: &EditorSession, scope: EditScope| {
        let kept = s.host().capture(&[scope]).expect("a snapshot");
        kept.0.len()
    };
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["West"] }),
    );
    let parts = vec!["tableFilter".to_owned(), "layout".to_owned()];
    let pressed = size(&s, EditScope::Parts { sheet: 0, parts });
    assert!(pressed < 40_000, "a press keeps {pressed} bytes");
    let hidden = |s: &EditorSession| {
        let rows = s.host().sheets[0].row_info.values();
        rows.filter(|i| i.hidden == Some(true)).count()
    };
    assert_eq!(hidden(&s), 4_900);
    run(
        &mut s,
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 40, "text": "x" }),
    );
    let ranges = vec!["AO1".to_owned()];
    let typed = size(&s, EditScope::Cells { sheet: 0, ranges });
    assert!(typed < 40_000, "a keystroke keeps {typed} bytes");

    let marked = s.host().touched.len();
    step(&mut s, true);
    assert_eq!(s.host().touched.len(), marked - 1);
    step(&mut s, true);
    assert_eq!(hidden(&s), 0);
    step(&mut s, false);
    assert_eq!(hidden(&s), 4_900);
    step(&mut s, false);
    assert_eq!(s.host().touched.len(), marked);
}
