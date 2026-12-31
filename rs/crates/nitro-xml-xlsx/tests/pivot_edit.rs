// SPDX-License-Identifier: MIT
//! PivotTables made, changed, refreshed and removed (#624): the numbers, the cells they leave alone, undo, and the
//! saved file.
mod common;

use std::collections::BTreeMap;

use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::edit::pivots::{cell_json, items_json, pivot_json, suggest_json};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::sheet_access::CellIndex;
use nitro_xml_xlsx::view::cell_view::{cell_view, CellViewOptions};
use serde_json::{json, Value};

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");
const SAMPLE: &[u8] =
    include_bytes!("../../../../fixtures/real/xlsx/poi-ExcelPivotTableSample.xlsx");
const CHARTS: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-WithChartSheet.xlsx");
const CITIES: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-DataTableCities.xlsx");

fn sheet_named(s: &EditorSession, name: &str) -> u32 {
    let at = s.host().sheets.iter().position(|w| w.name == name);
    at.expect("sheet") as u32
}

/// Region, Rep, Date, Units and Sales on a sheet of their own.
fn sales() -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    s.apply_raw("addSheet", json!({"name": "Sales"}))
        .expect("sheet");
    let sheet = sheet_named(&s, "Sales");
    let rows = json!([
        ["Region", "Rep", "Date", "Units", "Sales"],
        ["East", "Ann", "1/5/2026", "1", "$10.00"],
        ["East", "Bo", "1/6/2026", "2", "$20.00"],
        ["West", "Ann", "1/5/2026", "3", "$30.00"],
        ["West", "Cy", "1/7/2026", "4", "$40.00"],
        ["", "Cy", "1/7/2026", "5", "$50.00"],
    ]);
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": sheet, "row": 0, "col": 0, "rows": rows}),
    )
    .expect("seed");
    (s, sheet)
}

fn text(s: &EditorSession, sheet: u32, row: u32, col: u32) -> String {
    let ws = &s.host().sheets[sheet as usize];
    let index = CellIndex::build(ws);
    let options = CellViewOptions::default();
    let view = cell_view(&s.host().workbook, ws, &index, row, col, options);
    // A currency format keeps the width of a closing bracket.
    view.text.trim_end().to_owned()
}

/// What the cells of a sheet show, blank ones left out of the ends.
fn shown(s: &EditorSession, sheet: u32) -> Vec<Vec<String>> {
    let ws = &s.host().sheets[sheet as usize];
    let rows = ws.cells.iter().map(|c| c.row + 1).max().unwrap_or(0);
    let mut out: Vec<Vec<String>> = (0..rows)
        .map(|r| {
            let cols = ws.cells.iter().filter(|c| c.row == r).map(|c| c.col + 1);
            let mut line: Vec<String> = (0..cols.max().unwrap_or(0))
                .map(|c| text(s, sheet, r, c))
                .collect();
            while line.last().is_some_and(String::is_empty) {
                line.pop();
            }
            line
        })
        .collect();
    while out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

fn refused(s: &mut EditorSession, id: &str, args: Value) -> String {
    s.apply_raw(id, args).expect_err("refused").to_string()
}

fn made(s: &mut EditorSession, data: u32, args: Value) -> u32 {
    let mut all = json!({"sheet": data, "row": 0, "col": 0});
    for (k, v) in args.as_object().expect("object") {
        all[k.as_str()] = v.clone();
    }
    s.apply_raw("createPivotTable", all).expect("create");
    s.host().workbook.active_sheet
}

#[test]
fn catches_a_refresh_that_changes_the_numbers_excel_saved() {
    // Catches: totals, order, captions or formats that differ from Excel's own for the same report and data.
    let mut done = 0;
    for bytes in [SAMPLE, CHARTS, CITIES] {
        let mut s = EditorSession::open(bytes).expect("open");
        for sheet in 0..s.host().sheets.len() as u32 {
            let names: Vec<(String, bool)> = s.host().sheets[sheet as usize]
                .pivot_tables
                .iter()
                .map(|p| (p.name.clone(), p.def.is_ok()))
                .collect();
            for (name, ok) in names {
                if !ok {
                    eprintln!("not refreshable: {name}");
                    continue;
                }
                let before = shown(&s, sheet);
                s.apply_raw("refreshPivotTables", json!({"sheet": sheet, "pivot": name}))
                    .expect("refresh");
                assert_eq!(shown(&s, sheet), before, "{name} on sheet {sheet}");
                done += 1;
            }
        }
    }
    assert!(done >= 6, "{done} refreshed");
}

#[test]
fn catches_a_new_pivot_table_with_wrong_totals_or_in_the_wrong_place() {
    // Catches: sums under the wrong heading, the format of the source lost, blanks dropped, or the report beside its data.
    let (mut s, data) = sales();
    let sheet = made(
        &mut s,
        data,
        json!({"rows": ["Region"], "columns": ["Rep"], "values": ["Sales"]}),
    );
    assert_eq!(sheet, data, "it goes in front of its data");
    let want = [
        vec![],
        vec![],
        vec!["Sum of Sales", "Column Labels"],
        vec!["Row Labels", "Ann", "Bo", "Cy", "Grand Total"],
        vec!["East", "$10.00", "$20.00", "", "$30.00"],
        vec!["West", "$30.00", "", "$40.00", "$70.00"],
        vec!["(blank)", "", "", "$50.00", "$50.00"],
        vec!["Grand Total", "$40.00", "$20.00", "$90.00", "$150.00"],
    ];
    assert_eq!(shown(&s, sheet), want);
    undo(&mut s);
    assert!(s.host().sheets.iter().all(|w| w.pivot_tables.is_empty()));
    assert_eq!(sheet_named(&s, "Sales"), data);
}

#[test]
fn catches_an_undo_that_leaves_the_fields_and_the_cells_apart() {
    // Catches: a step back that restores the cells but not what the Fields pane shows, or the other way round.
    let (mut s, data) = sales();
    let sheet = made(&mut s, data, json!({}));
    let at = json!({"sheet": sheet, "row": 2, "col": 0});
    let edit = |s: &mut EditorSession, more: Value| {
        let mut args = at.clone();
        for (k, v) in more.as_object().expect("object") {
            args[k.as_str()] = v.clone();
        }
        s.apply_raw("setPivotTable", args).expect("set");
        (
            shown(s, sheet),
            pivot_json(s.host(), sheet, &at).expect("fields"),
        )
    };
    let mut states = vec![(
        shown(&s, sheet),
        pivot_json(s.host(), sheet, &at).expect("fields"),
    )];
    for change in [
        json!({"rows": ["Region"]}),
        json!({"values": ["Units", {"field": "Sales", "function": "average", "name": "Typical sale"}]}),
        json!({"rows": ["Region", "Rep"]}),
        json!({"collapse": {"field": "Region", "item": "East"}}),
        json!({"hide": {"Rep": ["Bo"]}}),
        json!({"sort": {"Region": "descending"}}),
        json!({"layout": "tabular", "subtotals": false, "style": "PivotStyleMedium2"}),
        json!({"filters": ["Date"]}),
        json!({"grandTotalRow": false}),
    ] {
        let next = edit(&mut s, change.clone());
        assert_ne!(Some(&next), states.last(), "{change}");
        states.push(next);
    }
    while states.len() > 1 {
        states.pop();
        undo(&mut s);
        let at = &states[states.len() - 1];
        assert_eq!(&shown(&s, sheet), &at.0);
        let place = json!({"sheet": sheet, "pivot": "PivotTable1"});
        assert_eq!(pivot_json(s.host(), sheet, &place).expect("fields"), at.1);
    }
}

#[test]
fn catches_a_pivot_table_that_writes_over_other_cells_without_asking() {
    // Catches: a report growing over a person's notes, a table or another report.
    let (mut s, data) = sales();
    let put = json!({"sheet": data, "row": 0, "col": 0, "to": "H1", "rows": ["Region"], "values": ["Sales"]});
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": data, "row": 4, "col": 7, "rows": [["Note"]]}),
    )
    .expect("note");
    let why = refused(&mut s, "createPivotTable", put.clone());
    assert!(why.contains("already data"), "{why}");
    assert_eq!(text(&s, data, 4, 7), "Note");
    let mut over = put.clone();
    over["replace"] = json!(true);
    s.apply_raw("createPivotTable", over).expect("replaced");
    assert_eq!(text(&s, data, 4, 7), "Grand Total");
    let why = refused(&mut s, "createPivotTable", {
        let mut a = put;
        a["to"] = json!("G2");
        a["replace"] = json!(true);
        a
    });
    assert!(why.contains("overlap"), "{why}");
}

#[test]
fn catches_a_refresh_that_misses_new_rows_or_renamed_columns() {
    // Catches: figures typed after the report was made left out, and a report whose column was renamed.
    let (mut s, data) = sales();
    s.apply_raw(
        "createTable",
        json!({"sheet": data, "range": "A1:E6", "hasHeaders": true}),
    )
    .expect("table");
    let sheet = made(
        &mut s,
        data,
        json!({"rows": ["Region"], "values": ["Units"]}),
    );
    let data = data + 1;
    let total = |s: &EditorSession| shown(s, sheet).last().expect("row")[1].clone();
    assert_eq!(total(&s), "15");
    s.apply_raw(
        "setCellValue",
        json!({"sheet": data, "row": 1, "col": 3, "value": 101}),
    )
    .expect("typed");
    assert_eq!(total(&s), "15", "a report waits for Refresh");
    s.apply_raw("refreshPivotTables", json!({"sheet": sheet, "all": true}))
        .expect("refresh");
    assert_eq!(total(&s), "115");
    let source =
        &pivot_json(s.host(), sheet, &json!({"pivot": "PivotTable1"})).expect("json")["source"];
    assert!(
        source.as_str().is_some_and(|n| n.starts_with("Table")),
        "{source}"
    );
}

#[test]
fn catches_a_fields_pane_told_the_wrong_thing_about_a_cell() {
    // Catches: a filter button that opens another field, and a fold box that folds another item.
    let (mut s, data) = sales();
    let sheet = made(
        &mut s,
        data,
        json!({"rows": ["Region", "Rep"], "values": ["Units"], "filters": ["Date"]}),
    );
    let at = |r, c| cell_json(s.host(), sheet, r, c).unwrap_or(Value::Null);
    let text = shown(&s, sheet);
    assert_eq!(text[0], ["Date", "(All)"]);
    assert_eq!(at(0, 1)["field"], 2);
    assert_eq!(at(2, 0)["fields"], json!([0, 1]));
    assert_eq!(text[3][0], "East");
    assert_eq!(at(3, 0)["item"], "s:East");
    assert_eq!(
        at(4, 0),
        json!({"field": 1, "area": "item", "item": "s:Ann", "collapsed": false})
    );
    let args = json!({"pivot": "PivotTable1", "field": "Date"});
    let items = items_json(s.host(), sheet, &args).expect("items");
    let names: Vec<&str> = items["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    assert_eq!(names, ["1/5/2026", "1/6/2026", "1/7/2026"]);
    let from = suggest_json(s.host(), data + 1, &json!({"row": 2, "col": 2})).expect("source");
    assert_eq!(from["source"], "Sales!A1:E6");
}

/// Every part of a package, by name.
fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut package = Package::open(bytes).expect("package");
    let names: Vec<String> = package.part_names().map(str::to_owned).collect();
    names
        .into_iter()
        .filter_map(|n| Some((n.clone(), package.text(&n).ok()??.to_owned())))
        .collect()
}

/// Every relationship of the saved file reaches a part, and every part named for PivotTables is typed and reached.
fn check_links(bytes: &[u8]) {
    let all = parts(bytes);
    let mut package = Package::open(bytes).expect("package");
    let mut reached = Vec::new();
    for name in all.keys().filter(|n| !n.ends_with(".rels")) {
        let rels: Vec<_> = package
            .rels(name)
            .expect("rels")
            .values()
            .cloned()
            .collect();
        for rel in rels {
            if let Some(target) = package.target(name, &rel) {
                assert!(
                    package.has(&target),
                    "{name} points at {target}, which is not there"
                );
                reached.push(target);
            }
        }
    }
    for name in all
        .keys()
        .filter(|n| n.contains("pivot") && !n.ends_with(".rels"))
    {
        assert!(reached.contains(name), "nothing points at {name}");
        let ct = package.content_type(name).expect("typed");
        assert!(ct.contains("pivot"), "{name} is {ct}");
    }
}

#[test]
fn catches_a_saved_pivot_table_that_is_lost_or_changed_when_opened_again() {
    // Catches: parts Excel can't follow, fields, filters, folds or formats that don't survive the file, and a sheet
    // that reads differently after a refresh there.
    let (mut s, data) = sales();
    let sheet = made(
        &mut s,
        data,
        json!({"rows": ["Region", "Rep"], "columns": ["Date"], "values": ["Sales", {"field": "Units", "function": "max", "numberFormat": "0.000"}], "filters": ["Units"]}),
    );
    for change in [
        json!({"collapse": {"field": "Region", "item": "East"}}),
        json!({"hide": {"Rep": ["Bo"], "Units": ["5"]}}),
        json!({"sort": {"Region": "descending"}, "style": "PivotStyleMedium4", "bandedRows": true}),
    ] {
        let mut args = json!({"sheet": sheet, "pivot": "PivotTable1"});
        for (k, v) in change.as_object().expect("object") {
            args[k.as_str()] = v.clone();
        }
        s.apply_raw("setPivotTable", args).expect("set");
    }
    let at = json!({"pivot": "PivotTable1"});
    let saved = s.save(FIXTURE).expect("save");
    check_links(&saved);
    let mut again = EditorSession::open(&saved).expect("open");
    assert_eq!(shown(&again, sheet), shown(&s, sheet));
    let (was, now) = (
        pivot_json(s.host(), sheet, &at).expect("fields"),
        pivot_json(again.host(), sheet, &at).expect("fields"),
    );
    assert_eq!(now, was);
    again
        .apply_raw(
            "refreshPivotTables",
            json!({"sheet": sheet, "pivot": "PivotTable1"}),
        )
        .expect("refresh");
    assert_eq!(shown(&again, sheet), shown(&s, sheet));
    // Saved over itself, then removed: the parts go with it.
    let twice = again.save(&saved).expect("save");
    check_links(&twice);
    let count = |b: &[u8]| parts(b).keys().filter(|n| n.contains("pivot")).count();
    assert_eq!(count(&twice), count(&saved));
    again
        .apply_raw(
            "removePivotTable",
            json!({"sheet": sheet, "pivot": "PivotTable1"}),
        )
        .expect("remove");
    let gone = again.save(&saved).expect("save");
    check_links(&gone);
    assert_eq!(count(&gone), 0);
    assert!(!parts(&gone)["xl/workbook.xml"].contains("pivotCache"));
    assert!(shown(&again, sheet).is_empty());
}

#[test]
fn the_rows_behind_a_number_open_on_their_own_sheet() {
    // Catches: rows of another region or month in the list, filtered rows coming back, dates listed as numbers, a total that
    // lists one line's rows, and more than one undo step.
    let (mut s, data) = orders(false);
    let args = json!({"rows": ["Date"], "values": ["Units"], "group": {"Date": ["months", "years"]}, "hide": {"Date": ["Jul"]}});
    let sheet = made(&mut s, data, args);
    let row_of = |s: &EditorSession, label: &str| {
        let at = shown(s, sheet)
            .iter()
            .position(|r| r.first().is_some_and(|t| t == label));
        at.expect(label) as u32
    };
    let mut behind = |label: &str| -> Vec<String> {
        let (row, before) = (row_of(&s, label), s.host().sheets.len());
        let args = json!({"sheet": sheet, "row": row, "col": 1});
        s.apply_raw("showPivotDetails", args).expect("details");
        assert_eq!(s.host().sheets.len(), before + 1);
        let active = s.host().workbook.active_sheet;
        let table = nitro_xml_xlsx::table::live_tables(&s.host().sheets[active as usize]).count();
        assert_eq!(table, 1);
        let rows = shown(&s, active).into_iter().map(|r| r.join("|"));
        let rows = rows.collect();
        undo(&mut s);
        assert_eq!(s.host().sheets.len(), before);
        rows
    };
    assert_eq!(behind("Feb"), ["Date|Units", "2/14/2026|1", "2/1/2026|4"]);
    assert_eq!(
        behind("2025"),
        ["Date|Units", "12/31/2025|2", "11/3/2025|8"]
    );
    assert_eq!(behind("Grand Total").len(), 5, "July is filtered out");
    let label = json!({"sheet": sheet, "row": row_of(&s, "Feb"), "col": 0});
    refused(&mut s, "showPivotDetails", label);
}

/// Orders over two years, one of them with no date.
fn orders(blank: bool) -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    s.apply_raw("addSheet", json!({"name": "Orders"}))
        .expect("sheet");
    let sheet = sheet_named(&s, "Orders");
    let rows = json!([
        ["Date", "Units"],
        ["2/14/2026", "1"],
        ["12/31/2025", "2"],
        ["2/1/2026", "4"],
        ["11/3/2025", "8"],
        ["7/9/2026", "16"],
        [if blank { "" } else { "7/10/2026" }, "32"],
    ]);
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": sheet, "row": 0, "col": 0, "rows": rows}),
    )
    .expect("seed");
    (s, sheet)
}

#[test]
fn the_years_of_a_report_are_not_flagged_as_numbers_stored_as_text() {
    // Catches: the green error triangle on every year among a report's labels, with fixes that can't be made there.
    let (mut s, data) = orders(false);
    let args = json!({"rows": ["Date"], "values": ["Units"], "group": {"Date": ["years"]}});
    let sheet = made(&mut s, data, args);
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 0, "col": 9, "text": "'2025"}),
    )
    .expect("text beside the report");
    let target = SelectionTarget {
        sheet,
        row: 0,
        col: 0,
        range: "A1:J30".into(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    };
    let found = s.error_findings(&target).expect("findings");
    let at: Vec<(u32, u32)> = found.iter().map(|(r, c, _)| (*r, *c)).collect();
    assert_eq!(at, [(0, 9)], "only the text outside the report");
}

#[test]
fn dates_group_by_month_quarter_and_year_and_survive_the_file() {
    // Catches: a date in the wrong month or year, months in alphabetical order, February of two years as one line, the units
    // standing beside the date field instead of around it, more than one undo step, and a saved file whose groups are lost
    // or can't be followed.
    let (mut s, data) = orders(false);
    let args =
        json!({"rows": ["Date"], "values": ["Units"], "group": {"Date": ["months", "years"]}});
    let sheet = made(&mut s, data, args);
    let lines = |s: &EditorSession| -> Vec<String> {
        let all = shown(s, sheet).into_iter().map(|r| r.join("|"));
        all.filter(|l| !l.is_empty()).skip(1).collect()
    };
    let grouped = [
        "2025|10",
        "Nov|8",
        "Dec|2",
        "2026|53",
        "Feb|5",
        "Jul|48",
        "Grand Total|63",
    ];
    assert_eq!(lines(&s), grouped);
    let at = json!({"pivot": "PivotTable1"});
    let info = pivot_json(s.host(), sheet, &at).expect("fields");
    let names: Vec<&str> = (info["fields"].as_array().expect("fields").iter())
        .map(|f| f["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Date", "Units", "Years (Date)"]);
    assert_eq!(
        (&info["rows"], &info["fields"][0]["group"]),
        (&json!([2, 0]), &json!(["months", "years"]))
    );
    // The filter offers the months there are.
    let items = items_json(
        s.host(),
        sheet,
        &json!({"pivot": "PivotTable1", "field": "Date"}),
    )
    .expect("items");
    let texts: Vec<&str> = (items["items"].as_array().expect("items").iter())
        .map(|i| i["text"].as_str().expect("text"))
        .collect();
    assert_eq!(texts, ["Feb", "Jul", "Nov", "Dec"]);

    let saved = s.save(FIXTURE).expect("save");
    check_links(&saved);
    let all = parts(&saved);
    let xml = |word: &str| {
        &all.iter()
            .find(|(n, _)| n.contains(word) && !n.contains("_rels"))
            .expect(word)
            .1[..]
    };
    let cache = xml("pivotCacheDefinition");
    assert!(cache.contains("<fieldGroup par=\"2\" base=\"0\"><rangePr groupBy=\"months\" startDate=\"2025-11-03T00:00:00\" endDate=\"2026-07-11T00:00:00\"/><groupItems count=\"14\"><s v=\"&lt;11/3/2025\"/><s v=\"Jan\"/>"), "{cache}");
    assert!(cache.contains("name=\"Years (Date)\" numFmtId=\"0\" databaseField=\"0\"><fieldGroup base=\"0\"><rangePr groupBy=\"years\""), "{cache}");
    // A row holds the source's two columns.
    let records = xml("pivotCacheRecords");
    assert!(
        records.contains("<r><x v=\"0\"/><n v=\"1\"/></r>"),
        "{records}"
    );
    let mut again = EditorSession::open(&saved).expect("open");
    assert_eq!(pivot_json(again.host(), sheet, &at).expect("fields"), info);
    let refresh = json!({"sheet": sheet, "pivot": "PivotTable1"});
    again
        .apply_raw("refreshPivotTables", refresh)
        .expect("refresh");
    assert_eq!(lines(&again), grouped);

    let set = |s: &mut EditorSession, units: Value| {
        let args = json!({"sheet": sheet, "pivot": "PivotTable1", "group": {"Date": units}});
        s.apply_raw("setPivotTable", args).expect("group");
    };
    set(&mut again, json!(["quarters"]));
    assert_eq!(
        lines(&again),
        ["Qtr1|5", "Qtr3|48", "Qtr4|10", "Grand Total|63"]
    );
    set(&mut again, json!([]));
    assert_eq!(lines(&again).len(), 7, "{:?}", lines(&again));
    assert_eq!(lines(&again)[0], "11/3/2025|8");
    undo(&mut again);
    undo(&mut again);
    assert_eq!(lines(&again), grouped);
}

#[test]
fn dates_with_gaps_group_and_other_columns_are_refused() {
    // Catches: a row with no date left out of the totals, and text or numbers taken for dates.
    let (mut s, data) = orders(true);
    let args = json!({"rows": ["Date"], "values": ["Units"], "group": {"Date": ["years"]}});
    let sheet = made(&mut s, data, args);
    let last = shown(&s, sheet);
    let lines: Vec<String> = last.iter().map(|r| r.join("|")).collect();
    assert!(
        lines.ends_with(
            &["<11/3/2025|32", "2025|10", "2026|21", "Grand Total|63"].map(str::to_owned)
        ),
        "{lines:?}"
    );
    let args = json!({"sheet": sheet, "pivot": "PivotTable1", "group": {"Units": ["years"]}});
    assert!(refused(&mut s, "setPivotTable", args).contains("Cannot group that selection"));
}

#[test]
fn a_number_and_its_share_stand_side_by_side_and_survive_the_file() {
    // Catches: Show Values As that can't stand beside the number itself, a share shown as 0 or without its percent sign,
    // the number keeping the percent sign once it is a number again, and a file that comes back with plain numbers.
    let (mut s, data) = sales();
    let args = json!({"rows": ["Region"], "values": ["Sales", {"field": "Sales", "showAs": "percentOfTotal", "name": "Share"}]});
    let sheet = made(&mut s, data, args);
    let column = |s: &EditorSession, c: usize| -> Vec<String> {
        shown(s, sheet)
            .into_iter()
            .filter_map(|r| r.get(c).cloned())
            .collect()
    };
    let share = column(&s, 2);
    assert!(
        share.ends_with(&["33.33%", "100.00%"].map(str::to_owned)),
        "{share:?}"
    );
    assert!(
        column(&s, 1).contains(&"$150.00".to_owned()),
        "{:?}",
        column(&s, 1)
    );
    let saved = s.save(FIXTURE).expect("save");
    check_links(&saved);
    let again = EditorSession::open(&saved).expect("open");
    let at = json!({"pivot": "PivotTable1"});
    let info = pivot_json(again.host(), sheet, &at).expect("fields");
    assert_eq!(info["values"][1]["showAs"], "percentOfTotal");
    assert_eq!(shown(&again, sheet), shown(&s, sheet));
    let back = json!({"sheet": sheet, "pivot": "PivotTable1", "values": [{"field": "Sales", "name": "Share", "showAs": "normal"}]});
    s.apply_raw("setPivotTable", back).expect("back");
    assert!(
        column(&s, 1).contains(&"$150.00".to_owned()),
        "{:?}",
        column(&s, 1)
    );
}

#[test]
fn catches_a_save_that_rewrites_reports_nobody_touched() {
    // Catches: an unrelated edit, or one report's refresh, changing the parts of the others.
    let before = parts(CHARTS);
    let mut s = EditorSession::open(CHARTS).expect("open");
    let sheet = (0..s.host().sheets.len() as u32)
        .find(|i| {
            let list = &s.host().sheets[*i as usize].pivot_tables;
            list.first().is_some_and(|p| p.def.is_ok())
        })
        .expect("a report");
    let p = s.host().sheets[sheet as usize].pivot_tables[0].clone();
    s.apply_raw(
        "refreshPivotTables",
        json!({"sheet": sheet, "pivot": p.name}),
    )
    .expect("refresh");
    let saved = s.save(CHARTS).expect("save");
    check_links(&saved);
    let after = parts(&saved);
    let changed: Vec<&String> = before
        .iter()
        .filter(|(n, xml)| n.contains("pivotTables/pivotTable") && after.get(*n) != Some(xml))
        .map(|(n, _)| n)
        .collect();
    let mine: Vec<&String> = s
        .host()
        .sheets
        .iter()
        .flat_map(|w| &w.pivot_tables)
        .filter(|o| o.cache_part == p.cache_part)
        .filter_map(|o| o.part.as_ref())
        .collect();
    assert!(
        changed.iter().all(|c| mine.contains(c)),
        "{changed:?} against {mine:?}"
    );
    assert!(!changed.is_empty());
}

#[test]
fn catches_a_report_that_loses_its_data_when_the_sheet_is_renamed_or_rows_are_inserted() {
    // Catches: a cache still reading the old name or the old rows, in the editor and in the saved file.
    let (mut s, data) = sales();
    made(
        &mut s,
        data,
        json!({"rows": ["Region"], "values": ["Units"]}),
    );
    let saved = s.save(FIXTURE).expect("save");
    let mut s = EditorSession::open(&saved).expect("open");
    let data = sheet_named(&s, "Sales");
    s.apply_raw("renameSheet", json!({"index": data, "name": "Q1 'raw' in"}))
        .expect("rename");
    s.apply_raw("insertRows", json!({"sheet": data, "at": 0, "count": 2}))
        .expect("insert");
    let again = s.save(&saved).expect("save");
    check_links(&again);
    let cache = parts(&again)
        .into_iter()
        .find(|(n, _)| n.contains("pivotCacheDefinition") && !n.contains("_rels"))
        .expect("cache")
        .1;
    assert!(
        cache.contains("<worksheetSource ref=\"A3:E8\" sheet=\"Q1 'raw' in\"/>")
            || cache.contains("<worksheetSource ref=\"A3:E8\" sheet=\"Q1 &apos;raw&apos; in\"/>"),
        "{cache}"
    );
    let sheet = data - 1;
    let before = shown(&s, sheet);
    s.apply_raw("refreshPivotTables", json!({"sheet": sheet, "all": true}))
        .expect("refresh");
    assert_eq!(shown(&s, sheet), before);
}

#[test]
fn catches_a_copied_sheet_whose_report_shares_the_first_ones_parts() {
    // Catches: two sheets that point at one definition, which Excel repairs by dropping it.
    let mut s = EditorSession::open(SAMPLE).expect("open");
    let sheet = (0..s.host().sheets.len() as u32)
        .find(|i| !s.host().sheets[*i as usize].pivot_tables.is_empty())
        .expect("a report");
    s.apply_raw("duplicateSheet", json!({"index": sheet}))
        .expect("copy");
    let saved = s.save(SAMPLE).expect("save");
    check_links(&saved);
    let again = EditorSession::open(&saved).expect("open");
    let mut names: Vec<&String> = again
        .host()
        .sheets
        .iter()
        .flat_map(|w| w.pivot_tables.iter().filter_map(|p| p.part.as_ref()))
        .collect();
    let all = names.len();
    names.dedup();
    assert_eq!(names.len(), all);
    assert_eq!(shown(&again, sheet), shown(&s, sheet + 1));
}

fn lines(s: &EditorSession, sheet: u32) -> Vec<String> {
    shown(s, sheet).iter().map(|r| r.join("|")).collect()
}

/// `s` saved and opened again: the same report, which can be changed as before.
fn round_trip(s: &EditorSession, sheet: u32) -> EditorSession {
    let saved = s.save(FIXTURE).expect("save");
    check_links(&saved);
    let mut again = EditorSession::open(&saved).expect("open");
    let was = shown(s, sheet);
    assert_eq!(shown(&again, sheet), was);
    let at = json!({"sheet": sheet, "pivot": "PivotTable1"});
    again
        .apply_raw("refreshPivotTables", at.clone())
        .expect("refresh");
    assert_eq!(shown(&again, sheet), was, "worked out again from the file");
    let told = |s: &EditorSession| pivot_json(s.host(), sheet, &at).expect("fields");
    assert_eq!(told(&again), told(s));
    again
}

#[test]
fn a_calculated_field_is_added_changed_renamed_and_deleted() {
    // Catches: a new calculated field that isn't in Values, a rename that breaks the formulas naming it, one that is
    // lost, or counted as a column of the data, in the saved file, an undo that leaves it, and one put in rows.
    let (mut s, data) = sales();
    let args = json!({"rows": ["Region"], "values": ["Sales", "Per Unit"], "calculated": {"Per Unit": "=Sales/units"}});
    let sheet = made(&mut s, data, args);
    let want = [
        "Row Labels|Sum of Sales|Sum of Per Unit",
        "East|$30.00|10",
        "West|$70.00|10",
        "(blank)|$50.00|10",
        "Grand Total|$150.00|10",
    ];
    assert_eq!(lines(&s, sheet)[2..], want);
    let set = |calculated: Value| json!({"sheet": sheet, "pivot": "PivotTable1", "calculated": calculated});
    let at = json!({"pivot": "PivotTable1"});
    let fields =
        |s: &EditorSession| pivot_json(s.host(), sheet, &at).expect("fields")["fields"].clone();
    assert_eq!(fields(&s)[5]["formula"], "Sales/Units");
    assert_eq!(fields(&s)[5]["inFormula"], "'Per Unit'");
    s.apply_raw("setPivotTable", set(json!({"Double": "'Per Unit'*2"})))
        .expect("a second");
    s.apply_raw("setPivotTable", set(json!({"Per Unit": {"name": "Price"}})))
        .expect("rename");
    assert_eq!(fields(&s)[6]["formula"], "Price*2");
    assert_eq!(lines(&s, sheet)[3], "East|$30.00|10|20");
    let mut again = round_trip(&s, sheet);

    // A slip in one is a sentence, and changes nothing.
    for (bad, why) in [
        (json!({"X": "Salez*2"}), "no field called Salez"),
        (json!({"X": "A1*2"}), "can't use cells"),
        (json!({"X": "Sales*("}), "problem with this formula"),
        (json!({"Price": "Double"}), "comes back to itself"),
        (json!({"Sales": "Units"}), "already exists"),
        (json!({"Price": null}), "part of the formula of Double"),
    ] {
        let said = refused(&mut again, "setPivotTable", set(bad.clone()));
        assert!(said.contains(why), "{bad}: {said}");
    }
    let rows = json!({"sheet": sheet, "pivot": "PivotTable1", "rows": ["Price"]});
    assert!(refused(&mut again, "setPivotTable", rows).contains("only go in Values"));

    again
        .apply_raw(
            "setPivotTable",
            set(json!({"Double": null, "Price": "Units"})),
        )
        .expect("delete");
    assert_eq!(lines(&again, sheet)[3], "East|$30.00|3");
    assert_eq!(fields(&again).as_array().map(Vec::len), Some(6));
    undo(&mut again);
    assert_eq!(lines(&again, sheet)[3], "East|$30.00|10|20");
}

#[test]
fn numbers_group_into_steps_and_survive_the_file() {
    // Catches: a column of numbers that can't be grouped, set ends that are lost in the file, groups that don't follow
    // new data at a refresh, a sum of the grouped column itself that counts instead, and no way back.
    let (mut s, data) = sales();
    let args = json!({"rows": ["Units"], "values": ["Units"], "group": {"Units": {"by": 2}}});
    let sheet = made(&mut s, data, args);
    assert_eq!(
        lines(&s, sheet)[2..],
        [
            "Row Labels|Sum of Units",
            "1-2|3",
            "3-5|12",
            "Grand Total|15"
        ]
    );
    let set =
        |group: Value| json!({"sheet": sheet, "pivot": "PivotTable1", "group": {"Units": group}});
    let mut again = round_trip(&s, sheet);
    let cell = json!({"sheet": data + 1, "row": 5, "col": 3, "text": "9"});
    again.apply_raw("setCellInput", cell).expect("new number");
    let all = json!({"sheet": sheet, "pivot": "PivotTable1"});
    again.apply_raw("refreshPivotTables", all).expect("refresh");
    assert_eq!(
        lines(&again, sheet)[3..],
        ["1-2|3", "3-4|7", "7-9|9", "Grand Total|19"]
    );
    s.apply_raw("setPivotTable", set(json!({"start": 2, "end": 4, "by": 1})))
        .expect("ends");
    let want = ["<2|1", "2|2", "3-4|7", ">4|5", "Grand Total|15"];
    assert_eq!(lines(&s, sheet)[3..], want);
    round_trip(&s, sheet);
    let said = refused(&mut s, "setPivotTable", set(json!({"by": 0})));
    assert!(said.contains("above 0"), "{said}");
    s.apply_raw("setPivotTable", set(json!([]))).expect("apart");
    assert_eq!(lines(&s, sheet)[3], "1|1");
    let text = json!({"sheet": sheet, "pivot": "PivotTable1", "group": {"Region": {"by": 1}}});
    assert!(refused(&mut s, "setPivotTable", text).contains("Cannot group that selection"));
}

#[test]
fn running_totals_and_differences_survive_the_file() {
    // Catches: a base field or item that comes back as another, a running total shown as a percentage, a difference that
    // is lost when a field moves, and years, a calculated field and a base field mixed up by their places in the file.
    let (mut s, data) = orders(false);
    let args = json!({
        "rows": ["Date"], "group": {"Date": ["months", "years"]}, "calculated": {"Twice": "Units*2"},
        "values": [
            {"field": "Units", "showAs": "runTotal", "base": "Date", "name": "So far"},
            {"field": "Twice", "showAs": "difference", "name": "Change"},
            {"field": "Units", "function": "sum", "showAs": "percent", "base": "Years (Date)", "baseItem": "2025", "name": "Of 2025"},
        ],
    });
    let sheet = made(&mut s, data, args);
    let at = json!({"pivot": "PivotTable1"});
    let info = pivot_json(s.host(), sheet, &at).expect("fields");
    let values = &info["values"];
    assert_eq!(values[0]["base"], 0);
    assert_eq!(values[0]["baseItem"], Value::Null);
    assert_eq!(values[1]["baseItem"], "previous");
    assert_eq!(values[2]["baseItem"], "s:2025");
    assert_eq!(values[2]["numberFormat"], "0.00%");
    assert_eq!(values[0]["numberFormat"], "General");
    println!("{}", lines(&s, sheet).join("\n"));
    let again = round_trip(&s, sheet);
    let told = nitro_xml_xlsx::edit::pivots::list_json(
        nitro_xml_xlsx::view::sheets_ref::AllSheetsRef::Dense(&again.host().sheets),
    );
    assert_eq!(told[0]["values"][2]["base"], "Years (Date)");
    assert_eq!(told[0]["calculated"]["Twice"], "Units*2");

    // The base field leaves the report: Excel shows #N/A until it is back.
    let set = |v: Value| {
        let mut args = json!({"sheet": sheet, "pivot": "PivotTable1"});
        for (k, v) in v.as_object().expect("object") {
            args[k.as_str()] = v.clone();
        }
        args
    };
    s.apply_raw("setPivotTable", set(json!({"rows": ["Years (Date)"]})))
        .expect("move");
    assert!(
        lines(&s, sheet)[3].starts_with("2025|#N/A"),
        "{:?}",
        lines(&s, sheet)
    );
}
