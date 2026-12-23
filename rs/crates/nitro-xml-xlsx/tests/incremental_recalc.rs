// SPDX-License-Identifier: MIT
//! Incremental recalculation after a commit must give the values a full recalculation gives.

use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{
    formula_cells_json, EditorSession, SelectionTarget, SessionCalculator, WarmProgress,
};
use serde_json::{json, Value};
use std::time::Duration;

const FIXTURE: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");
/// First column of the block the test writes (AE), clear of the fixture's own cells (A:T).
const C0: u32 = 30;
const ROWS: u32 = 24;

/// Small deterministic generator: the sequence of edits is the same on every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as u32) % bound
    }
}

fn addr(col: u32, row: u32) -> String {
    let mut name = String::new();
    let mut n = col + 1;
    while n > 0 {
        name.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    format!("{name}{}", row + 1)
}

fn set(s: &mut EditorSession, sheet: u32, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": sheet, "row": row, "col": col, "text": text }),
    )
    .expect("setCellInput");
}

/// Chains (column to column and down a column), growing ranges, cross-sheet references both ways,
/// text results, and the volatile functions, on two sheets named S1 and S2.
fn build() -> Vec<u8> {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    s.apply_raw("addSheet", json!({ "name": "S2" }))
        .expect("addSheet");
    s.apply_raw("renameSheet", json!({ "index": 0, "name": "S1" }))
        .expect("rename");
    for r in 0..ROWS {
        let a = |c: u32, row: u32| addr(C0 + c, row);
        set(&mut s, 0, r, C0, &format!("{}", r + 1));
        set(&mut s, 0, r, C0 + 1, &format!("={}*2", a(0, r)));
        let chain = if r == 0 {
            format!("={}", a(1, r))
        } else {
            format!("={}+{}", a(1, r), a(2, r - 1))
        };
        set(&mut s, 0, r, C0 + 2, &chain);
        set(
            &mut s,
            0,
            r,
            C0 + 3,
            &format!("=S2!{}+{}", a(0, r), a(1, r)),
        );
        set(
            &mut s,
            0,
            r,
            C0 + 4,
            &format!("=SUM({}:{})", a(0, 0), a(0, r)),
        );
        set(
            &mut s,
            0,
            r,
            C0 + 5,
            &format!("=IF({}>10,\"hi\",\"lo\")&{}", a(0, r), a(4, r)),
        );
        set(&mut s, 1, r, C0, &format!("=S1!{}-1", a(2, r)));
        set(
            &mut s,
            1,
            r,
            C0 + 1,
            &format!("=SUM(S1!{}:{})+{}", a(0, 0), a(0, r), a(0, r)),
        );
    }
    set(&mut s, 0, 0, C0 + 6, &format!("=OFFSET({},2,0)", a0(0, 0)));
    set(
        &mut s,
        0,
        1,
        C0 + 6,
        &format!("=INDIRECT(\"{}\")", a0(0, 3)),
    );
    set(&mut s, 0, 2, C0 + 6, "=RAND()");
    set(&mut s, 0, 3, C0 + 6, &format!("=RAND()*0+{}", a0(4, 5)));
    set(
        &mut s,
        0,
        4,
        C0 + 6,
        &format!("=SUM(S2!{}:{})", a0(0, 0), a0(1, 9)),
    );
    let out = s.save(FIXTURE).expect("save");
    // The saved file holds formulas with their cached values, like a workbook from Excel.
    out
}

fn a0(col: u32, row: u32) -> String {
    addr(C0 + col, row)
}

/// Every formula value after recalculating the whole workbook from scratch.
fn full_values(host: &XlsxHost) -> Value {
    let mut copy = host.clone();
    let mut calc = SessionCalculator::from_host(&copy);
    calc.full(&mut copy);
    formula_cells_json(&copy)
}

fn without_rand(values: Value) -> Vec<Value> {
    values
        .as_array()
        .expect("array")
        .iter()
        .filter(|cell| {
            let formula = cell["f"].as_str().unwrap_or("");
            // A range written into the free columns may cover the RAND cell, which a fresh engine
            // draws differently.
            let free = cell["col"].as_u64().unwrap_or(0) >= u64::from(C0 + 7);
            let free_range = free && formula.contains("SUM(");
            // So may a reference to the RAND cell itself (S1, row 3, column C0 + 6).
            let rand_ref = format!("S1!{}", addr(C0 + 6, 2));
            let free_rand = free && formula.contains(&rand_ref);
            !formula.contains("RAND(") && !free_range && !free_rand
        })
        .cloned()
        .collect()
}

fn rand_cell(host: &XlsxHost) -> Value {
    formula_cells_json(host)
        .as_array()
        .expect("array")
        .iter()
        .find(|cell| cell["f"] == "RAND()")
        .expect("the RAND cell")["v"]
        .clone()
}

/// Applies one edit; false when it was an undo or redo (which may have nothing to undo or redo).
fn random_edit(s: &mut EditorSession, rng: &mut Lcg) -> bool {
    let sheet = rng.next(2);
    let row = rng.next(ROWS);
    let free = C0 + 7 + rng.next(2);
    let cell = |rng: &mut Lcg| {
        let (sheet, col) = (rng.next(2), rng.next(7));
        let name = if sheet == 0 { "S1" } else { "S2" };
        (name, addr(C0 + col, rng.next(ROWS)))
    };
    match rng.next(10) {
        // A number, text, or nothing into an input cell.
        0..=2 => {
            let text = match rng.next(6) {
                0 => "text".to_owned(),
                1 => String::new(),
                _ => format!("{}", rng.next(1000)),
            };
            set(s, sheet, row, C0, &text);
        }
        // A formula cell overwritten by a number, then (sometimes) put back.
        3 => {
            let col = C0 + 1 + rng.next(5);
            set(s, 0, row, col, &format!("{}", rng.next(50)));
        }
        4 => {
            let col = C0 + 1;
            set(s, 0, row, col, &format!("={}*2", addr(C0, row)));
        }
        // A new formula in the free columns: a reference, a range, or a cross-sheet reference.
        5 | 6 => {
            let (s1, a) = cell(rng);
            let (s2, b) = cell(rng);
            let text = match rng.next(3) {
                0 => format!("={s1}!{a}+1"),
                1 => format!("=SUM({s1}!{a}:{b})"),
                _ => format!("={s1}!{a}*{s2}!{b}"),
            };
            // Both corners of a range must name cells of one sheet.
            let text = if text.starts_with("=SUM") {
                format!("=SUM({s1}!{a}:{})", b.as_str())
            } else {
                text
            };
            set(s, sheet, row, free, &text);
        }
        7 => set(s, sheet, row, free, ""),
        // A pasted block over input and formula columns: numbers, blanks and references.
        8 => {
            let (h, w) = (1 + rng.next(3), 1 + rng.next(3));
            // Clear of the RAND cell's column.
            let col = C0 + rng.next(3);
            let rows: Vec<Vec<String>> = (0..h)
                .map(|_| {
                    (0..w)
                        .map(|_| match rng.next(4) {
                            0 => String::new(),
                            // The input column only: a reference to the RAND cell differs in a fresh engine.
                            1 => {
                                let name = if rng.next(2) == 0 { "S1" } else { "S2" };
                                format!("={name}!{}+1", addr(C0, rng.next(ROWS)))
                            }
                            _ => format!("{}", rng.next(1000)),
                        })
                        .collect()
                })
                .collect();
            s.apply_raw(
                "setCellBlock",
                json!({ "sheet": sheet, "row": row.min(ROWS - h), "col": col, "rows": rows }),
            )
            .expect("setCellBlock");
        }
        _ => {
            let id = if rng.next(2) == 0 {
                "edit.undo"
            } else {
                "edit.redo"
            };
            s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
                .expect("undo or redo");
            return false;
        }
    }
    true
}

fn run(seed: u64, warm: bool) {
    let mut s = EditorSession::open(&build()).expect("reopen");
    if warm {
        while matches!(
            s.warm_calc(Duration::from_millis(5)),
            WarmProgress::Working(_)
        ) {}
    }
    let mut rng = Lcg(seed);
    let mut rand_before = rand_cell(s.host());
    let mut edits_before = 0;
    for step in 0..60 {
        let edited = random_edit(&mut s, &mut rng);
        let expected = without_rand(full_values(s.host()));
        let got = without_rand(formula_cells_json(s.host()));
        assert_eq!(
            got, expected,
            "seed {seed} warm {warm} step {step}: incremental values differ from a full recalculation"
        );
        let rand_now = rand_cell(s.host());
        // The first commit of an engine draws the number the file's own engine drew first.
        if edited && edits_before > 0 {
            assert_ne!(
                rand_now, rand_before,
                "seed {seed} step {step}: a volatile formula must recalculate on every commit"
            );
        }
        rand_before = rand_now;
        edits_before += u32::from(edited);
        assert_eq!(
            s.host().stale,
            s.host().stale_by_scan(),
            "seed {seed} step {step}: incremental stale marks differ from a scan"
        );
    }
}

/// Edits made while the engine is still being built wait for it; once it is done every formula
/// has what a full recalculation gives, and the stale marks are what a scan finds.
fn run_during_build(seed: u64) -> u32 {
    static BOOK: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let mut s = EditorSession::open(BOOK.get_or_init(build)).expect("reopen");
    // The first slice creates the engine and starts the build; a zero budget leaves most of it.
    let _ = s.warm_calc(Duration::ZERO);
    let mut rng = Lcg(seed);
    let mut deferred = 0;
    // Short sessions: an edit that cannot wait (a cell removed, an undo) ends the build early.
    for step in 0..8 {
        random_edit(&mut s, &mut rng);
        if s.calc_pending() {
            deferred += 1;
        }
        if rng.next(12) == 0 {
            let _ = s.warm_calc(Duration::ZERO);
        }
        if !s.calc_pending() {
            assert_eq!(
                without_rand(formula_cells_json(s.host())),
                without_rand(full_values(s.host())),
                "seed {seed} step {step}: values differ from a full recalculation after the build"
            );
        }
    }
    while matches!(
        s.warm_calc(Duration::from_millis(5)),
        WarmProgress::Working(_)
    ) {}
    assert_eq!(
        without_rand(formula_cells_json(s.host())),
        without_rand(full_values(s.host())),
        "seed {seed}: values differ from a full recalculation once the build finished"
    );
    assert_eq!(
        s.host().stale,
        s.host().stale_by_scan(),
        "seed {seed}: stale marks differ from a scan once the build finished"
    );
    deferred
}

#[test]
fn edits_taken_during_the_build_equal_a_full_recalculation_once_it_is_done() {
    // Catches: an edit made while the engine is still being built being dropped or applied to a
    // grid that is only partly copied, leaving formulas that read it with their old values.
    let deferred: u32 = (1..=40).map(run_during_build).sum();
    assert!(
        deferred > 60,
        "only {deferred} edits were taken during a build"
    );
}

#[test]
fn incremental_recalculation_equals_full_recalculation_after_random_edits() {
    // Catches: a commit recalculating fewer formulas than the ones its change reaches (a dependent
    // dropped from the dirty set, a stale index after a formula edit, a volatile formula skipped),
    // which the open-time and scripted parity runs never exercise on a graph this tangled.
    for seed in 1..=6 {
        run(seed, false);
        run(seed, true);
    }
}

fn value_at(host: &XlsxHost, row: u32, col: u32) -> Value {
    formula_cells_json(host)
        .as_array()
        .expect("array")
        .iter()
        .find(|cell| cell["sheet"] == 0 && cell["row"] == row && cell["col"] == col)
        .expect("the formula cell")["v"]
        .clone()
}

fn finish_build(s: &mut EditorSession) {
    while matches!(
        s.warm_calc(Duration::from_millis(5)),
        WarmProgress::Working(_)
    ) {}
}

#[test]
fn a_save_during_the_build_writes_calculated_values() {
    // Catches: a save made while the engine is still being built writing the dependents of the
    // edits taken meanwhile with their old cached values, which a reader that does not recalculate
    // (a viewer, pandas, a diff of the XML) takes for the truth.
    let book = build();
    let mut s = EditorSession::open(&book).expect("open");
    let _ = s.warm_calc(Duration::ZERO);
    set(&mut s, 0, 3, C0, "500");
    set(&mut s, 0, 7, C0, "250");
    assert!(
        s.calc_pending(),
        "the edits must have been taken during the build"
    );
    let saved = s.save_settled(&book).expect("save");
    // The host alone, not a session: opening a session fills in cached values that are missing,
    // which would hide a save that wrote none.
    let reopened = XlsxHost::open(&saved).expect("reopen");
    // Sheet 0 only: the writer keeps the original XML of a sheet no edit touched, so the cached
    // values of S2 (which read S1) are the file's old ones with or without the build.
    let on_edited_sheet = |values: Vec<Value>| -> Vec<Value> {
        values
            .into_iter()
            .filter(|cell| cell["sheet"] == 0)
            .collect()
    };
    assert_eq!(
        on_edited_sheet(without_rand(formula_cells_json(&reopened))),
        on_edited_sheet(without_rand(full_values(s.host()))),
        "cached values in the saved file differ from a full recalculation"
    );
}

#[test]
fn a_formula_typed_during_the_build_shows_its_result_when_it_reads_only_plain_values() {
    // Catches: a new formula showing its previous result for the whole build when everything it
    // reads is already known, or showing a result worked out from values a queued edit is about
    // to change.
    let mut s = EditorSession::open(&build()).expect("open");
    let _ = s.warm_calc(Duration::ZERO);
    let free = C0 + 7;
    // AE3 holds 3 and no queued edit touched it: the result is known at once.
    set(&mut s, 0, 20, free, "=AE3*2");
    assert!(s.calc_pending());
    assert_eq!(value_at(s.host(), 20, free), json!(6));
    // AE5 is being changed by a queued edit: the formula waits for the build.
    set(&mut s, 0, 4, C0, "100");
    set(&mut s, 0, 21, free, "=AE5*2");
    assert_ne!(value_at(s.host(), 21, free), json!(200));
    finish_build(&mut s);
    assert_eq!(value_at(s.host(), 21, free), json!(200));
    assert_eq!(value_at(s.host(), 20, free), json!(6));
}
