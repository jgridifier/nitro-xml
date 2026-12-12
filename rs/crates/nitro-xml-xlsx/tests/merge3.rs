// SPDX-License-Identifier: MIT
//! Three-way merge of two edited copies of one workbook (#698): a local copy and a newer revision
//! found in storage (a colleague in Excel, an agent, another tab), both edited from one base.
mod common;

use common::workbook;
use nitro_xml_xlsx::edit::merge3::{merge3, MergeOptions, Prefer};
use nitro_xml_xlsx::editor::EditorSession;
use serde_json::{json, Value};

/// `base` with `ops` (`(command id, args)`) applied and saved, as another editor would.
fn edited(base: &[u8], ops: &[(&str, Value)]) -> Vec<u8> {
    let mut ed = EditorSession::open(base).expect("open");
    for (id, args) in ops {
        ed.apply_raw(id, args.clone())
            .unwrap_or_else(|e| panic!("{id}: {e:?}"));
    }
    ed.save(base).expect("save")
}

fn set(sheet: u32, a1: &str, text: &str) -> (&'static str, Value) {
    let a = nitro_xml_xlsx::parse_address(a1).unwrap();
    (
        "setCellInput",
        json!({"sheet": sheet, "row": a.row, "col": a.col, "text": text}),
    )
}

fn text(bytes: &[u8], a1: &str) -> String {
    let ed = EditorSession::open(bytes).expect("open merged");
    let a = nitro_xml_xlsx::parse_address(a1).unwrap();
    ed.input_text(0, a.row, a.col)
}

fn merge(base: &[u8], mine: &[u8], theirs: &[u8], prefer: Prefer) -> (Vec<u8>, Value) {
    let out = merge3(base, mine, theirs, &MergeOptions { prefer }).expect("merge");
    (out.bytes, out.report)
}

#[test]
fn disjoint_cell_edits_from_both_sides_survive() {
    // Catches: a save over a newer stored revision dropping the colleague's edit (last writer wins).
    let base = workbook("");
    let mine = edited(&base, &[set(0, "C1", "mine"), set(0, "A3", "=A1+A2")]);
    let theirs = edited(&base, &[set(0, "D5", "theirs")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(text(&bytes, "C1"), "mine");
    assert_eq!(text(&bytes, "A3"), "=A1+A2");
    assert_eq!(text(&bytes, "D5"), "theirs");
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(report["applied"]["cells"], 2, "{report}");
}

#[test]
fn a_cell_both_sides_changed_is_a_conflict_with_all_three_values_and_the_chosen_side_wins() {
    // Catches: one side's value silently replacing the other's, and a conflict that does not say what each side had.
    let base = workbook("");
    let mine = edited(&base, &[set(0, "A2", "200")]);
    let theirs = edited(&base, &[set(0, "A2", "300")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(text(&bytes, "A2"), "300");
    assert_eq!(report["conflictCount"], 1);
    let c = &report["conflicts"][0];
    assert_eq!(c["kind"], "cell");
    assert_eq!(c["cell"], "A2");
    assert_eq!(
        (c["base"].clone(), c["mine"].clone(), c["theirs"].clone()),
        (json!(2.0), json!(200.0), json!(300.0))
    );
    assert_eq!(c["kept"], "theirs");
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert_eq!(text(&bytes, "A2"), "200");
    assert_eq!(report["conflicts"][0]["kept"], "mine");
}

#[test]
fn the_same_change_on_both_sides_is_not_a_conflict() {
    // Catches: two people typing the same fix being asked to choose between identical values.
    let base = workbook("");
    let mine = edited(&base, &[set(0, "B4", "Done"), set(0, "C1", "x")]);
    let theirs = edited(&base, &[set(0, "B4", "Done")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(text(&bytes, "B4"), "Done");
    assert_eq!(text(&bytes, "C1"), "x");
    assert_eq!(report["conflictCount"], 0, "{report}");
}

#[test]
fn rows_inserted_in_the_stored_copy_move_this_sides_edits_with_their_row() {
    // Catches: merging by address after a colleague inserted rows, which writes this side's edit onto the wrong row.
    let base = workbook("");
    // Here: B10 (row of 10) becomes Done. There: 2 rows inserted above row 3.
    let mine = edited(&base, &[set(0, "B10", "Done")]);
    let theirs = edited(
        &base,
        &[("insertRows", json!({"sheet": 0, "at": 2, "count": 2}))],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(text(&bytes, "A12"), "10", "theirs' shift kept");
    assert_eq!(text(&bytes, "B12"), "Done", "{report}");
    assert_eq!(
        text(&bytes, "B10"),
        "Open",
        "the row that now sits at 10 (base row 8) is untouched"
    );
    assert_eq!(report["conflictCount"], 0, "{report}");
}

#[test]
fn columns_inserted_in_the_stored_copy_move_this_sides_edits_with_their_column() {
    // Catches: a column inserted by an agent shifting every column, so this side's edit lands one column left.
    let base = workbook("");
    let mine = edited(&base, &[set(0, "B7", "Review")]);
    let theirs = edited(
        &base,
        &[("insertColumns", json!({"sheet": 0, "at": 1, "count": 1}))],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(text(&bytes, "C7"), "Review", "{report}");
    assert_eq!(text(&bytes, "B7"), "");
    assert_eq!(text(&bytes, "C8"), "Open");
}

#[test]
fn rows_inserted_here_are_inserted_there_with_their_cells() {
    // Catches: rows added on this side being dropped, or written over the colleague's rows instead of inserted.
    let base = workbook("");
    let mine = edited(
        &base,
        &[
            ("insertRows", json!({"sheet": 0, "at": 4, "count": 1})),
            set(0, "A5", "new"),
            set(0, "B5", "row"),
        ],
    );
    let theirs = edited(&base, &[set(0, "B15", "Edited")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["applied"]["rowsInserted"], 1, "{report}");
    assert_eq!(text(&bytes, "A4"), "4");
    assert_eq!(text(&bytes, "A5"), "new");
    assert_eq!(text(&bytes, "B5"), "row");
    assert_eq!(text(&bytes, "A6"), "5");
    assert_eq!(
        text(&bytes, "B16"),
        "Edited",
        "theirs' edit moved down with its row"
    );
}

#[test]
fn a_row_deleted_here_is_deleted_there_only_when_they_left_it_alone() {
    // Catches: deleting a row the colleague just edited, which throws their edit away without a word.
    let base = workbook("");
    let mine = edited(
        &base,
        &[("deleteRows", json!({"sheet": 0, "at": 5, "count": 1}))],
    );
    let theirs = edited(&base, &[set(0, "D1", "note")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["applied"]["rowsDeleted"], 1, "{report}");
    assert_eq!(text(&bytes, "A6"), "7");
    assert_eq!(text(&bytes, "D1"), "note");

    let theirs = edited(&base, &[set(0, "B6", "Keep me")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["applied"]["rowsDeleted"], 0, "{report}");
    assert_eq!(text(&bytes, "B6"), "Keep me");
    assert_eq!(report["conflicts"][0]["kind"], "rowDeletedHereChangedThere");
}

#[test]
fn a_format_change_here_and_a_value_change_there_on_one_cell_both_survive() {
    // Catches: treating a cell as one unit, so bolding a cell here conflicts with (or undoes) a new value there.
    let base = workbook("");
    let mine = edited(
        &base,
        &[(
            "applyStyle",
            json!({"sheet": 0, "range": "A8", "patch": {"font": {"bold": true}}}),
        )],
    );
    let theirs = edited(&base, &[set(0, "A8", "88")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(report["applied"]["formats"], 1, "{report}");
    assert_eq!(text(&bytes, "A8"), "88");
    let ed = EditorSession::open(&bytes).unwrap();
    let h = ed.host();
    let id = h.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == 7 && c.col == 0)
        .and_then(|c| c.style_id);
    assert!(
        nitro_xml_xlsx::styles::style_at(&h.workbook.styles, id)
            .font
            .bold
            == Some(true),
        "bold carried"
    );
}

#[test]
fn no_change_here_returns_the_stored_copy_byte_for_byte() {
    // Catches: a merge that rewrites the colleague's file (and loses Excel-only markup) when there is nothing to merge.
    let base = workbook("");
    let theirs = edited(&base, &[set(0, "A1", "x")]);
    let (bytes, report) = merge(&base, &base, &theirs, Prefer::Theirs);
    assert_eq!(bytes, theirs);
    assert_eq!(report["result"], "theirs");
}

#[test]
fn a_sheet_renamed_here_is_renamed_there_and_unmerged_changes_are_listed() {
    // Catches: a rename lost in the merge, and changes the merge cannot carry (notes) disappearing unreported.
    let base = workbook("");
    let mine = edited(
        &base,
        &[
            ("renameSheet", json!({"index": 0, "name": "Budget"})),
            (
                "setNote",
                json!({"sheet": 0, "row": 0, "col": 3, "text": "check", "author": "Ana"}),
            ),
        ],
    );
    let theirs = edited(&base, &[set(0, "C2", "x")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let ed = EditorSession::open(&bytes).unwrap();
    assert_eq!(ed.host().sheets[0].name, "Budget");
    assert_eq!(text(&bytes, "C2"), "x");
    let unmerged = report["unmerged"].as_array().unwrap();
    assert!(unmerged.iter().any(|u| u["what"] == "notes"), "{report}");
}

fn real(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/real/xlsx")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

#[test]
fn real_workbooks_keep_edits_from_both_sides_and_report_no_conflicts() {
    // Catches: alignment or save drift on Excel-made files (shared strings, styles, many sheets)
    // that a generated workbook never exercises, e.g. a disjoint edit read as a row move.
    for name in [
        "usgov-census-NST-EST2024-POP.xlsx",
        "poi-DataTableCities.xlsx",
        "usgov-fhwa-2022-vm1.xlsx",
        "poi-FormulaEvalTestData_Copy.xlsx",
        "usgov-eia-MER-T01.01.xlsx",
        "poi-46535.xlsx",
    ] {
        let base = real(name);
        let mine = edited(&base, &[set(0, "AE900", "mine")]);
        let theirs = edited(&base, &[set(0, "AF901", "theirs")]);
        let started = std::time::Instant::now();
        let (out, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
        let took = started.elapsed();
        assert_eq!(report["conflictCount"], 0, "{name}: {report}");
        assert_eq!(text(&out, "AE900"), "mine", "{name}: {report}");
        assert_eq!(text(&out, "AF901"), "theirs", "{name}: {report}");
        assert!(
            took < std::time::Duration::from_secs(5),
            "{name}: merge took {took:?}"
        );
    }
}

#[test]
fn a_hundred_thousand_cells_with_rows_inserted_there_merge_in_reasonable_time() {
    // Catches: quadratic alignment on big sheets (gap pairing or similarity scans) that would
    // freeze a save on the files people actually co-edit.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
    let base = std::fs::read(path).expect("read");
    let mine = edited(&base, &[set(0, "C500", "mine")]);
    let theirs = edited(
        &base,
        &[("insertRows", json!({"sheet": 0, "at": 10, "count": 3}))],
    );
    let started = std::time::Instant::now();
    let (out, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let took = started.elapsed();
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(text(&out, "C503"), "mine", "{report}");
    eprintln!("100k merge: {took:?}");
    assert!(took < std::time::Duration::from_secs(30), "took {took:?}");
}

fn merged_ranges(bytes: &[u8]) -> Vec<String> {
    let ed = EditorSession::open(bytes).expect("open merged");
    let mut out: Vec<String> = ed.host().sheets[0]
        .merges
        .iter()
        .map(|m| {
            format!(
                "{}{}:{}{}",
                nitro_xml_xlsx::address::column_label(m.start.col),
                m.start.row + 1,
                nitro_xml_xlsx::address::column_label(m.end.col),
                m.end.row + 1
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn merged_cells_made_here_follow_their_rows_when_rows_were_inserted_there() {
    // Catches: a merge made here dropped, or landing on the wrong rows after the stored copy
    // inserted rows above it.
    let base = workbook("");
    let mine = edited(
        &base,
        &[(
            "mergeCells",
            json!({"sheet": 0, "range": "D5:E6", "confirm": true}),
        )],
    );
    let theirs = edited(
        &base,
        &[("insertRows", json!({"sheet": 0, "at": 1, "count": 2}))],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(merged_ranges(&bytes), vec!["D7:E8".to_string()], "{report}");
    assert_eq!(report["applied"]["mergedCells"], 1, "{report}");
}

#[test]
fn a_merge_removed_here_is_removed_there_and_their_new_merge_stays() {
    // Catches: unmerging here being lost, or removing a merge the stored copy added on its own.
    let start = workbook("");
    let base = edited(
        &start,
        &[(
            "mergeCells",
            json!({"sheet": 0, "range": "D2:E2", "confirm": true}),
        )],
    );
    let mine = edited(&base, &[("unmerge", json!({"sheet": 0, "range": "D2:E2"}))]);
    let theirs = edited(
        &base,
        &[(
            "mergeCells",
            json!({"sheet": 0, "range": "D9:F9", "confirm": true}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(merged_ranges(&bytes), vec!["D9:F9".to_string()], "{report}");
}

#[test]
fn column_width_and_row_height_changed_here_survive_rows_and_columns_inserted_there() {
    // Catches: widths and heights listed as unmerged, or applied to the old index after the
    // stored copy moved rows and columns; and rows plus columns inserted together there
    // throwing off the alignment of this side's cell edits.
    let base = workbook("");
    let mine = edited(
        &base,
        &[
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "width": 30}),
            ),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [4], "height": 40}),
            ),
            set(0, "B5", "Done"),
        ],
    );
    let theirs = edited(
        &base,
        &[
            ("insertRows", json!({"sheet": 0, "at": 0, "count": 1})),
            ("insertColumns", json!({"sheet": 0, "at": 0, "count": 1})),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(text(&bytes, "C6"), "Done", "{report}");
    let ed = EditorSession::open(&bytes).unwrap();
    let s = &ed.host().sheets[0];
    let width = s
        .columns
        .iter()
        .find(|c| c.min <= 2 && 2 <= c.max)
        .and_then(|c| c.width);
    assert_eq!(width, Some(30.0), "{report}");
    assert_eq!(
        s.row_info.get(&5).and_then(|r| r.height),
        Some(40.0),
        "{report}"
    );
    assert!(
        !report["unmerged"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["what"] == "columns"),
        "{report}"
    );
}

#[test]
fn a_row_height_both_sides_changed_is_a_conflict_and_the_chosen_side_wins() {
    // Catches: one side's row height silently overwriting the other's with no conflict entry.
    let base = workbook("");
    let mine = edited(
        &base,
        &[(
            "setRowHeight",
            json!({"sheet": 0, "rows": [2], "height": 40}),
        )],
    );
    let theirs = edited(
        &base,
        &[(
            "setRowHeight",
            json!({"sheet": 0, "rows": [2], "height": 25}),
        )],
    );
    for (prefer, want) in [(Prefer::Theirs, 25.0), (Prefer::Mine, 40.0)] {
        let (bytes, report) = merge(&base, &mine, &theirs, prefer);
        assert_eq!(report["conflicts"][0]["kind"], "rowFormat", "{report}");
        let ed = EditorSession::open(&bytes).unwrap();
        let h = ed.host().sheets[0].row_info.get(&2).and_then(|r| r.height);
        assert_eq!(h, Some(want), "{report}");
    }
}

fn rules(bytes: &[u8], sheet: u32) -> Vec<(String, String)> {
    let ed = EditorSession::open(bytes).expect("open merged");
    let mut out: Vec<(String, String)> = ed
        .host()
        .sheet(sheet)
        .expect("sheet")
        .data_validations
        .iter()
        .map(|r| {
            (
                r.validation_type.clone(),
                r.ranges
                    .iter()
                    .map(nitro_xml_xlsx::format_range)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect();
    out.sort();
    out
}

fn validate(sheet: u32, sqref: &str, spec: Value) -> (&'static str, Value) {
    (
        "setDataValidation",
        json!({"sheet": sheet, "sqref": sqref, "spec": spec}),
    )
}

#[test]
fn validation_added_here_follows_rows_inserted_there_and_theirs_stays() {
    // Catches: a dropdown added here lost in the merge (it used to be listed as unmerged), or landing on the wrong rows.
    let base = workbook("");
    let mine = edited(
        &base,
        &[validate(
            0,
            "B3:B5",
            json!({"type":"list","formula1":"\"Yes,No\""}),
        )],
    );
    let theirs = edited(
        &base,
        &[
            ("insertRows", json!({"sheet": 0, "at": 0, "count": 2})),
            validate(
                0,
                "D1",
                json!({"type":"whole","formula1":"1","formula2":"9"}),
            ),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(
        rules(&bytes, 0),
        [
            ("list".into(), "B5:B7".into()),
            ("whole".into(), "D1".into())
        ],
        "{report}"
    );
    assert_eq!(report["applied"]["dataValidations"], 1, "{report}");
    assert!(
        !report["unmerged"].to_string().contains("dataValidations"),
        "{report}"
    );
}

#[test]
fn validation_removed_here_is_removed_there_and_overlapping_rules_conflict() {
    // Catches: a rule deleted here coming back from their copy, and two different rules on one cell merged silently.
    let base = edited(
        &workbook(""),
        &[validate(
            0,
            "A1:A3",
            json!({"type":"list","formula1":"\"a,b\""}),
        )],
    );
    let mine = edited(
        &base,
        &[("clearDataValidation", json!({"sheet": 0, "sqref": "A1:A3"}))],
    );
    let theirs = edited(&base, &[set(0, "C1", "x")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert!(rules(&bytes, 0).is_empty(), "{report}");
    assert_eq!(text(&bytes, "C1"), "x");

    let mine = edited(
        &base,
        &[validate(
            0,
            "C2",
            json!({"type":"whole","formula1":"1","formula2":"5"}),
        )],
    );
    let theirs = edited(
        &base,
        &[validate(
            0,
            "C1:C3",
            json!({"type":"decimal","formula1":"0","formula2":"1"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflicts"][0]["kind"], "dataValidation", "{report}");
    assert!(rules(&bytes, 0).contains(&("decimal".into(), "C1:C3".into())));
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    let got = rules(&bytes, 0);
    assert!(got.contains(&("whole".into(), "C2".into())), "{got:?}");
    assert!(
        !got.iter().any(|r| r.0 == "decimal" && r.1.contains("C2")),
        "{got:?}"
    );
}

fn names(bytes: &[u8]) -> Vec<(String, String, Option<u32>)> {
    let ed = EditorSession::open(bytes).expect("open merged");
    let mut out: Vec<_> = ed
        .host()
        .workbook
        .defined_names
        .iter()
        .map(|n| (n.name.clone(), n.formula.clone(), n.local_sheet))
        .collect();
    out.sort();
    out
}

fn define(name: &str, formula: &str) -> (&'static str, Value) {
    ("defineName", json!({"name": name, "formula": formula}))
}

#[test]
fn names_defined_on_both_sides_are_kept_and_one_name_two_ways_is_a_conflict() {
    // Catches: a named range defined here lost in the merge, and one name given two ranges merged silently.
    let base = workbook("");
    let mine = edited(
        &base,
        &[
            define("Totals", "Sheet1!$A$1:$A$3"),
            define("Rate", "Sheet1!$B$1"),
        ],
    );
    let theirs = edited(
        &base,
        &[
            define("Region", "Sheet1!$C$1:$C$9"),
            define("Rate", "Sheet1!$B$2"),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let got = names(&bytes);
    assert!(
        got.contains(&("Totals".into(), "Sheet1!$A$1:$A$3".into(), None)),
        "{got:?}"
    );
    assert!(
        got.contains(&("Region".into(), "Sheet1!$C$1:$C$9".into(), None)),
        "{got:?}"
    );
    assert!(
        got.contains(&("Rate".into(), "Sheet1!$B$2".into(), None)),
        "{got:?}"
    );
    assert_eq!(report["conflicts"][0]["kind"], "definedName", "{report}");
    assert_eq!(report["applied"]["definedNames"], 1, "{report}");
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert!(names(&bytes).contains(&("Rate".into(), "Sheet1!$B$1".into(), None)));
}

#[test]
fn a_sheet_added_here_arrives_there_with_its_cells_formats_and_validation() {
    // Catches: a new sheet made here listed as unmerged and lost when the stored copy wins.
    let base = workbook("");
    let mine = edited(
        &base,
        &[
            ("addSheet", json!({"name": "Q4"})),
            set(1, "A1", "Region"),
            set(1, "B2", "=Sheet1!A1*2"),
            (
                "setColumnWidth",
                json!({"sheet": 1, "cols": [0], "width": 24}),
            ),
            ("mergeCells", json!({"sheet": 1, "range": "C1:D1"})),
            validate(1, "A2:A9", json!({"type":"list","formula1":"\"N,S\""})),
            (
                "defineName",
                json!({"name": "Q4Region", "formula": "Q4!$A$2:$A$9"}),
            ),
        ],
    );
    let theirs = edited(&base, &[set(0, "C3", "theirs")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let ed = EditorSession::open(&bytes).unwrap();
    let h = ed.host();
    assert_eq!(h.sheets.len(), 2, "{report}");
    assert_eq!(h.sheets[1].name, "Q4");
    assert_eq!(ed.input_text(1, 0, 0), "Region");
    assert_eq!(ed.input_text(1, 1, 1), "=Sheet1!A1*2");
    assert_eq!(ed.input_text(0, 2, 2), "theirs");
    assert_eq!(rules(&bytes, 1), [("list".into(), "A2:A9".into())]);
    assert_eq!(h.sheets[1].merges.len(), 1);
    assert!(h.sheets[1]
        .columns
        .iter()
        .any(|c| c.min == 0 && c.width.is_some_and(|w| w > 20.0)));
    assert!(names(&bytes).iter().any(|n| n.0 == "Q4Region"), "{report}");
    assert_eq!(report["applied"]["sheetsAdded"], 1, "{report}");
    assert!(
        !report["unmerged"].to_string().contains("addedSheet"),
        "{report}"
    );
}

#[test]
fn a_sheet_added_on_both_sides_with_one_name_keeps_both() {
    // Catches: their new sheet replaced by ours, or a save Excel refuses for two sheets with one name.
    let base = workbook("");
    let mine = edited(
        &base,
        &[("addSheet", json!({"name": "Notes"})), set(1, "A1", "mine")],
    );
    let theirs = edited(
        &base,
        &[
            ("addSheet", json!({"name": "Notes"})),
            set(1, "A1", "theirs"),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let ed = EditorSession::open(&bytes).unwrap();
    let sheets: Vec<_> = ed.host().sheets.iter().map(|s| s.name.clone()).collect();
    assert_eq!(sheets, ["Sheet1", "Notes", "Notes (2)"], "{report}");
    assert_eq!(ed.input_text(1, 0, 0), "theirs");
    assert_eq!(ed.input_text(2, 0, 0), "mine");
    assert_eq!(report["conflicts"][0]["kind"], "sheetAddedBothSides");
}
