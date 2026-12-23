// SPDX-License-Identifier: MIT
//! Slicers of PivotTables (#1466): what a press does to the report, undo, and the saved file.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::edit::slicers::{describe, source_json};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::sheet_access::CellIndex;
use nitro_xml_xlsx::view::cell_view::{cell_view, CellViewOptions};
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use serde_json::{json, Value};

const PLAIN: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn run(s: &mut EditorSession, id: &str, args: Value) {
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn at(s: &EditorSession, name: &str) -> usize {
    let mut all = s.host().sheets.iter();
    all.position(|w| w.name == name).expect("sheet")
}

/// Five sales, and `PivotTable1` on the sheet `Report`: Sales by Region.
fn report() -> EditorSession {
    let mut s = EditorSession::open(PLAIN).expect("open");
    run(&mut s, "addSheet", json!({ "name": "Sales" }));
    let data = at(&s, "Sales");
    let rows = json!([
        ["Region", "Rep", "Sales"],
        ["East", "Ann", "10"],
        ["East", "Bo", "20"],
        ["West", "Ann", "30"],
        ["West", "Cy", "40"],
        ["", "Cy", "50"],
    ]);
    run(
        &mut s,
        "setCellBlock",
        json!({ "sheet": data, "row": 0, "col": 0, "rows": rows }),
    );
    run(&mut s, "addSheet", json!({ "name": "Report" }));
    run(
        &mut s,
        "createPivotTable",
        json!({ "sheet": data, "source": "Sales!A1:C6", "to": "Report!A3", "rows": ["Region"], "values": ["Sales"] }),
    );
    s
}

/// The body of the report as `label=number` pieces.
fn body(s: &EditorSession, sheet: &str) -> String {
    let ws = &s.host().sheets[at(s, sheet)];
    let index = CellIndex::build(ws);
    let text = |r, c| {
        let options = CellViewOptions::default();
        cell_view(&s.host().workbook, ws, &index, r, c, options).text
    };
    let table = &ws.pivot_tables[0].location;
    (table.start.row + 1..=table.end.row)
        .map(|r| format!("{}={}", text(r, 0), text(r, 1)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The buttons as `text`, with `-` for one that is off and `~` for one with no rows left.
fn buttons(s: &EditorSession, name: &str) -> String {
    let h = s.host();
    let slicer = h.slicer(name).unwrap_or_else(|| panic!("no slicer {name}"));
    let sheets = AllSheetsRef::Dense(&h.sheets);
    let all = describe(&h.workbook, sheets, 0, slicer).expect("live");
    let show = |i: &Value| {
        let off = if i["selected"] == true { "" } else { "-" };
        let dim = if i["hasData"] == true { "" } else { "~" };
        format!("{off}{dim}{}", i["text"].as_str().expect("text"))
    };
    let items = all["items"].as_array().expect("items").iter().map(show);
    items.collect::<Vec<_>>().join(" ")
}

fn step(s: &mut EditorSession, id: &str) {
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect(id);
}

fn with_slicers() -> EditorSession {
    let mut s = report();
    let sheet = at(&s, "Report");
    run(
        &mut s,
        "insertSlicer",
        json!({ "sheet": sheet, "row": 3, "col": 0, "fields": ["Region", "Rep"] }),
    );
    s
}

const ALL: &str = "East=30 West=70 (blank)=50 Grand Total=150";

// Catches: a slicer of a field that is not in the report changing nothing, its filter staying after undo or after the
// slicer is deleted (nothing would show it), or the other slicer not dimming what has no rows left.
#[test]
fn a_press_filters_the_report_by_any_field() {
    let mut s = report();
    let sheet = at(&s, "Report");
    let from = source_json(s.host(), sheet as u32, 3, 0);
    assert_eq!(from["fields"], json!(["Region", "Rep", "Sales"]));
    run(
        &mut s,
        "insertSlicer",
        json!({ "sheet": sheet, "row": 3, "col": 0, "fields": ["Region", "Rep"] }),
    );
    assert_eq!(body(&s, "Report"), ALL);
    assert_eq!(buttons(&s, "Rep"), "Ann Bo Cy");
    assert_eq!(buttons(&s, "Region"), "East West (blank)");

    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Rep", "items": ["Ann"] }),
    );
    assert_eq!(body(&s, "Report"), "East=10 West=30 Grand Total=40");
    assert_eq!(buttons(&s, "Rep"), "Ann -Bo -Cy");
    assert_eq!(buttons(&s, "Region"), "East West ~(blank)");
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Region", "items": ["West"] }),
    );
    assert_eq!(body(&s, "Report"), "West=30 Grand Total=30");
    assert_eq!(buttons(&s, "Rep"), "Ann -Cy -~Bo");

    step(&mut s, "edit.undo");
    assert_eq!(body(&s, "Report"), "East=10 West=30 Grand Total=40");
    assert_eq!(buttons(&s, "Region"), "East West ~(blank)");
    step(&mut s, "edit.redo");
    assert_eq!(buttons(&s, "Region"), "-East West -~(blank)");
    step(&mut s, "edit.undo");

    // The report's own filter and the slicer are one.
    run(
        &mut s,
        "setPivotTable",
        json!({ "sheet": sheet, "pivot": "PivotTable1", "hide": { "Region": ["East"] } }),
    );
    assert_eq!(buttons(&s, "Region"), "-East West ~(blank)");

    run(&mut s, "deleteSlicer", json!({ "name": "Rep" }));
    assert_eq!(body(&s, "Report"), "West=70 (blank)=50 Grand Total=120");
    step(&mut s, "edit.undo");
    assert_eq!(body(&s, "Report"), "West=30 Grand Total=30");
    assert_eq!(buttons(&s, "Rep"), "Ann -Cy -~Bo");
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Rep", "items": null }),
    );
    let e = s.apply_raw("setSlicerItems", json!({ "name": "Rep", "items": null }));
    assert!(e
        .expect_err("nothing to clear")
        .to_string()
        .contains("already"));
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut pkg = Package::open(bytes).expect("zip");
    let text = pkg.text(name).expect("part").map(str::to_owned);
    text.unwrap_or_else(|| panic!("{name} is missing"))
}

// Catches: a saved slicer that lost its PivotTable, its buttons or its filter, one whose numbers no longer point at the
// data's values after the data changed, or a save of something else that rewrites it.
#[test]
fn a_saved_slicer_comes_back_and_still_works() {
    let mut s = with_slicers();
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Rep", "items": ["Ann", "Bo"] }),
    );
    run(
        &mut s,
        "setSlicer",
        json!({ "name": "Region", "hideNoData": true, "descending": true }),
    );
    let bytes = s.save(PLAIN).expect("save");
    let cache = part(&bytes, "xl/slicerCaches/slicerCache2.xml");
    let report_id = s.host().sheets[at(&s, "Report")].sheet_id;
    assert!(
        cache.contains(&format!(
            "sourceName=\"Rep\"><pivotTables><pivotTable tabId=\"{report_id}\" name=\"PivotTable1\"/></pivotTables><data><tabular pivotCacheId=\"1\"><items count=\"3\"><i x=\"0\" s=\"1\"/><i x=\"1\" s=\"1\"/><i x=\"2\"/></items></tabular></data>"
        )),
        "{cache}"
    );
    let data = part(&bytes, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(data.contains("<x14:pivotCacheDefinition pivotCacheId=\"1\"/>"));
    let table = part(&bytes, "xl/pivotTables/pivotTable1.xml");
    assert!(table.contains("<item h=\"1\" x=\"2\"/>"), "{table}");
    let book = part(&bytes, "xl/workbook.xml");
    assert!(book.contains("<definedName name=\"Slicer_Rep\">#N/A</definedName>"));

    let mut again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!(body(&again, "Report"), "East=30 West=30 Grand Total=60");
    assert_eq!(buttons(&again, "Rep"), "Ann Bo -Cy");
    assert_eq!(buttons(&again, "Region"), "West East");
    // Another edit leaves the parts as they are.
    run(
        &mut again,
        "setCellInput",
        json!({ "sheet": 0, "row": 40, "col": 0, "text": "x" }),
    );
    let other = again.save(&bytes).expect("save");
    for name in [
        "xl/slicerCaches/slicerCache2.xml",
        "xl/slicers/slicer1.xml",
        "xl/pivotTables/pivotTable1.xml",
    ] {
        assert_eq!(part(&other, name), part(&bytes, name), "{name}");
    }

    // New data puts another rep in front: the numbers in the cache follow.
    let data = at(&again, "Sales");
    run(
        &mut again,
        "setCellInput",
        json!({ "sheet": data, "row": 1, "col": 1, "text": "Zoe" }),
    );
    run(
        &mut again,
        "refreshPivotTables",
        json!({ "sheet": 0, "all": true }),
    );
    assert_eq!(buttons(&again, "Rep"), "Ann Bo -Cy Zoe");
    run(
        &mut again,
        "setSlicerItems",
        json!({ "name": "Rep", "items": ["Zoe"] }),
    );
    assert_eq!(body(&again, "Report"), "East=10 Grand Total=10");
    let third = EditorSession::open(&again.save(&bytes).expect("save")).expect("reopen");
    assert_eq!(buttons(&third, "Rep"), "-Ann -Bo -Cy Zoe");
    assert_eq!(body(&third, "Report"), "East=10 Grand Total=10");
}

// Catches: slicers that lose a renamed PivotTable, outlive a deleted one, take over a new one with its name, or a copied
// sheet whose slicers filter the original.
#[test]
fn slicers_follow_their_pivot_table() {
    let mut s = with_slicers();
    let sheet = at(&s, "Report");
    run(
        &mut s,
        "setPivotTable",
        json!({ "sheet": sheet, "pivot": "PivotTable1", "name": "Totals" }),
    );
    assert_eq!(buttons(&s, "Rep"), "Ann Bo Cy");
    run(&mut s, "duplicateSheet", json!({ "index": sheet }));
    let copy = s
        .host()
        .sheets
        .iter()
        .position(|w| w.name == "Report (2)")
        .expect("copy");
    assert_eq!(s.host().slicers_on(copy).count(), 2);
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Rep 1", "items": ["Cy"] }),
    );
    assert_eq!(body(&s, "Report"), ALL);
    assert_eq!(body(&s, "Report (2)"), "West=40 (blank)=50 Grand Total=90");
    let bytes = s.save(PLAIN).expect("save");
    let again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!(buttons(&again, "Rep 1"), "-Ann -Bo Cy");
    assert_eq!(buttons(&again, "Rep"), "Ann Bo Cy");

    let sheet = at(&s, "Report");
    run(
        &mut s,
        "removePivotTable",
        json!({ "sheet": sheet, "pivot": "Totals" }),
    );
    assert!(s.host().slicer("Rep").is_none());
    step(&mut s, "edit.undo");
    assert_eq!(buttons(&s, "Rep"), "Ann Bo Cy");
    assert_eq!(body(&s, "Report"), ALL);
}

// Catches: a slicer of months or years whose buttons point at other groups once saved, months out of order, and an ungroup
// that leaves a slicer filtering by a field that is gone.
#[test]
fn slicers_filter_by_groups_of_dates() {
    let mut s = report();
    let data = at(&s, "Sales");
    let days = [
        "Day",
        "11/3/2025",
        "12/31/2025",
        "2/14/2026",
        "2/1/2026",
        "7/9/2026",
    ];
    for (row, text) in days.iter().enumerate() {
        run(
            &mut s,
            "setCellInput",
            json!({ "sheet": data, "row": row, "col": 1, "text": text }),
        );
    }
    let sheet = at(&s, "Report");
    let group =
        |units: Value| json!({ "sheet": sheet, "pivot": "PivotTable1", "group": { "Day": units } });
    let mut first = group(json!(["months", "years"]));
    first["source"] = json!("Sales!A1:C6");
    run(&mut s, "setPivotTable", first);
    run(
        &mut s,
        "insertSlicer",
        json!({ "sheet": sheet, "row": 3, "col": 0, "fields": ["Day", "Years (Day)"] }),
    );
    assert_eq!(buttons(&s, "Day"), "Feb Jul Nov Dec");
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Years (Day)", "items": ["2026"] }),
    );
    run(
        &mut s,
        "setSlicerItems",
        json!({ "name": "Day", "items": ["Feb", "Dec"] }),
    );
    let filtered = "West=70 Grand Total=70";
    assert_eq!(body(&s, "Report"), filtered);
    assert_eq!(buttons(&s, "Day"), "Feb -Jul -~Nov ~Dec");
    let bytes = s.save(PLAIN).expect("save");
    // Places in the lists of groups: `<11/3/2025`, Jan, Feb ... Dec, `>7/10/2026`.
    let cache = part(&bytes, "xl/slicerCaches/slicerCache1.xml");
    assert!(cache.contains("<items count=\"14\"><i x=\"0\" s=\"1\" nd=\"1\"/><i x=\"1\" s=\"1\" nd=\"1\"/><i x=\"2\" s=\"1\"/>"), "{cache}");
    let mut again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!(body(&again, "Report"), filtered);
    assert_eq!(buttons(&again, "Day"), "Feb -Jul -~Nov ~Dec");
    assert_eq!(buttons(&again, "Years (Day)"), "-2025 2026");
    run(
        &mut again,
        "setSlicerItems",
        json!({ "name": "Day", "items": null }),
    );
    assert_eq!(body(&again, "Report"), "West=70 (blank)=50 Grand Total=120");

    let e = again.apply_raw("setPivotTable", group(json!(["months"])));
    let e = e.expect_err("a slicer uses the years").to_string();
    assert!(e.contains("Delete the slicer Years (Day) first"), "{e}");
}
