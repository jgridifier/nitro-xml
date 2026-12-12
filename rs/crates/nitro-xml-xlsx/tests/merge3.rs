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
