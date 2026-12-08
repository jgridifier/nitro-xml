// SPDX-License-Identifier: MIT
//! A save writes the cached values a recalculation changed into worksheet parts no edit rewrote (#1077).
mod common;

use common::{part, zip};
use nitro_xml_opc::edit::{EditHost, EditScope};
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::write::save_xlsx;
use serde_json::json;

fn cell(r: &str, f: &str, v: &str, t: &str) -> String {
    let t = if t.is_empty() {
        String::new()
    } else {
        format!(" t=\"{t}\"")
    };
    format!("<c r=\"{r}\"{t}>{f}<v>{v}</v></c>")
}

fn fx(text: &str) -> String {
    format!("<f>{text}</f>")
}

fn sheet(rows: &[String]) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\">{}</row></sheetData></worksheet>", rows.concat())
}

/// Five sheets as Excel would save them. `cached: false` drops every formula's `<v>`, so opening
/// the workbook calculates it in full: the reference the saved cached values must equal.
fn workbook(a1: &str, cached: bool) -> Vec<u8> {
    workbook_with(a1, cached, 0)
}

/// [`workbook`] with `filler` plain numbers on the Names sheet, to make the engine build long.
fn workbook_with(a1: &str, cached: bool, filler: u32) -> Vec<u8> {
    let c = |r: &str, f: &str, v: &str, t: &str| {
        if cached {
            cell(r, f, v, t)
        } else {
            format!("<c r=\"{r}\">{f}</c>")
        }
    };
    let shared = |r: &str, f: &str, v: &str| c(r, f, v, "");
    let s1 = sheet(&[
        cell("A1", "", a1, ""),
        cell("A2", "", "3", ""),
        cell("A3", "", "4", ""),
    ]);
    let s2 = sheet(&[
        c("A1", &fx("Sheet1!A1*2"), "4", ""),
        c("B1", &fx("A1+1"), "5", ""),
        shared(
            "D1",
            "<f t=\"shared\" ref=\"D1:D3\" si=\"0\">Sheet1!A1*10</f>",
            "20",
        ),
        shared("D2", "<f t=\"shared\" si=\"0\"/>", "30"),
        shared("D3", "<f t=\"shared\" si=\"0\"/>", "40"),
        c("E1", "<f t=\"array\" ref=\"E1\">Sheet1!A1+1</f>", "3", ""),
        c("F1", &fx("10/Sheet1!A1"), "5", ""),
        c("G1", &fx("IF(Sheet1!A1=0,\"none\",Sheet1!A1)"), "2", ""),
        c(
            "H1",
            &fx("IF(Sheet1!A1&gt;5,\"big\",\"small\")"),
            "small",
            "str",
        ),
        c("I1", &fx("Sheet1!A1&gt;5"), "0", "b"),
    ]);
    let s3 = sheet(&[
        c("A1", &fx("Sheet2!A1+Sheet2!B1"), "9", ""),
        c("B1", &fx("Sheet2!F1*2"), "10", ""),
    ]);
    let same = sheet(&[
        c("A1", &fx("Sheet1!A1*0"), "0", ""),
        c("B1", &fx("Sheet1!A1-Sheet1!A1"), "0", ""),
    ]);
    let mut names_cells = vec![c("A1", &fx("Rate*3"), "6", "")];
    names_cells.extend(
        (0..filler).map(|i| format!("</row><row r=\"{0}\"><c r=\"Z{0}\"><v>1</v></c>", i + 2)),
    );
    let names = sheet(&names_cells);
    let ct = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let overrides: String = (1..=5)
        .map(|i| format!("<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"{ct}.worksheet+xml\"/>"))
        .collect();
    let rels: String = (1..=5)
        .map(|i| format!("<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"))
        .collect();
    let list: String = ["Sheet1", "Sheet2", "Sheet3", "Same", "Names"]
        .iter()
        .enumerate()
        .map(|(i, n)| {
            format!(
                "<sheet name=\"{n}\" sheetId=\"{0}\" r:id=\"rId{0}\"/>",
                i + 1
            )
        })
        .collect();
    let head = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    zip(&[
        ("[Content_Types].xml", format!("{head}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{ct}.sheet.main+xml\"/>{overrides}</Types>")),
        ("_rels/.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("{head}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{list}</sheets><definedNames><definedName name=\"Rate\">Sheet1!$A$1</definedName></definedNames></workbook>")),
        ("xl/_rels/workbook.xml.rels", format!("{head}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>")),
        ("xl/worksheets/sheet1.xml", s1),
        ("xl/worksheets/sheet2.xml", s2),
        ("xl/worksheets/sheet3.xml", s3),
        ("xl/worksheets/sheet4.xml", same),
        ("xl/worksheets/sheet5.xml", names),
    ])
}

fn edit_a1(bytes: &[u8], text: &str) -> EditorSession {
    let mut s = EditorSession::open(bytes).expect("open");
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 0, "text": text }),
    )
    .expect("edit");
    s
}

/// Every cell value of the workbook as a non-calculating reader sees it.
fn values(bytes: &[u8]) -> Vec<(usize, u32, u32, String)> {
    host_values(&XlsxHost::open(bytes).expect("open saved"))
}

fn host_values(host: &XlsxHost) -> Vec<(usize, u32, u32, String)> {
    let mut out = Vec::new();
    for (i, sheet) in host.sheets.iter().enumerate() {
        for c in &sheet.cells {
            let v = match &c.value {
                DumpCellValue::NumberRaw(raw) => format!("Number({})", raw.parse::<f64>().unwrap()),
                other => format!("{other:?}"),
            };
            out.push((i, c.row, c.col, v));
        }
    }
    out.sort();
    out
}

#[test]
fn saved_dependents_on_untouched_sheets_equal_a_full_recalculation() {
    // Catches: a formula on a sheet no edit rewrote keeping its pre-edit cached value on save (#1077).
    for a1 in ["7", "0"] {
        let original = workbook("2", true);
        let saved = edit_a1(&original, a1).save(&original).unwrap();
        let oracle = EditorSession::open(&workbook(a1, false)).unwrap();
        let expected = host_values(oracle.host());
        assert_eq!(values(&saved), expected, "A1 := {a1}");
    }
}

#[test]
fn only_changed_values_are_rewritten_and_the_rest_stays_byte_for_byte() {
    // Catches: the patch regenerating a sheet, or rewriting a dependent whose value did not change.
    let original = workbook("2", true);
    let saved = edit_a1(&original, "7").save(&original).unwrap();
    // A formula that recalculates to the same value leaves its whole part untouched.
    for n in [4, 5].map(|i: u32| format!("xl/worksheets/sheet{i}.xml")) {
        let same = n.ends_with("sheet4.xml");
        assert_eq!(part(&saved, &n) == part(&original, &n), same, "{n}");
    }
    // Sheet2 changed in `<v>` only: the shared children keep their markup, D2 (A2 untouched) its bytes.
    let after = part(&saved, "xl/worksheets/sheet2.xml");
    let before = part(&original, "xl/worksheets/sheet2.xml");
    for kept in [
        "<f t=\"shared\" ref=\"D1:D3\" si=\"0\">Sheet1!A1*10</f>",
        "<c r=\"D2\"><f t=\"shared\" si=\"0\"/><v>30</v></c>",
        "<c r=\"D3\"><f t=\"shared\" si=\"0\"/><v>40</v></c>",
    ] {
        assert!(after.contains(kept) && before.contains(kept), "{kept}");
    }
    assert!(after.contains(
        "<c r=\"D1\"><f t=\"shared\" ref=\"D1:D3\" si=\"0\">Sheet1!A1*10</f><v>70</v></c>"
    ));
    assert!(after.contains(
        "<c r=\"H1\" t=\"str\"><f>IF(Sheet1!A1&gt;5,\"big\",\"small\")</f><v>big</v></c>"
    ));
    assert!(after.contains("<c r=\"I1\" t=\"b\"><f>Sheet1!A1&gt;5</f><v>1</v></c>"));
}

#[test]
fn a_value_that_changes_type_gets_its_new_t() {
    // Catches: a number cell turned error or string keeping t="n" (or an error keeping t="e" after it recovers).
    let original = workbook("2", true);
    let saved = edit_a1(&original, "0").save(&original).unwrap();
    let s2 = part(&saved, "xl/worksheets/sheet2.xml");
    assert!(s2.contains("<c r=\"F1\" t=\"e\"><f>10/Sheet1!A1</f><v>#DIV/0!</v></c>"));
    assert!(s2.contains(
        "<c r=\"G1\" t=\"str\"><f>IF(Sheet1!A1=0,\"none\",Sheet1!A1)</f><v>none</v></c>"
    ));
    let s3 = part(&saved, "xl/worksheets/sheet3.xml");
    assert!(s3.contains("<c r=\"B1\" t=\"e\"><f>Sheet2!F1*2</f><v>#DIV/0!</v></c>"));
    // And back: the error clears and the type attribute goes with it.
    let again = {
        let mut s = EditorSession::open(&saved).unwrap();
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 0, "row": 0, "col": 0, "text": "5" }),
        )
        .unwrap();
        s.save(&saved).unwrap()
    };
    let s3 = part(&again, "xl/worksheets/sheet3.xml");
    assert!(
        s3.contains("<c r=\"B1\"><f>Sheet2!F1*2</f><v>4</v></c>"),
        "{s3}"
    );
}

#[test]
fn an_edit_undone_saves_the_original_bytes() {
    // Catches: patched values surviving an undo that restored the originals.
    let original = workbook("2", true);
    let mut s = edit_a1(&original, "7");
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
    assert_eq!(s.save(&original).unwrap(), original);
}

/// Cached values as a reader that recalculates in full sees them: opening a saved file that asks
/// for `fullCalcOnLoad` calculates every formula.
fn full_recalc(saved: &[u8]) -> Vec<(usize, u32, u32, String)> {
    host_values(EditorSession::open(saved).unwrap().host())
}

#[test]
fn a_restored_snapshot_saves_current_values_on_untouched_sheets() {
    // Catches: a host restored from a whole-workbook snapshot (no replay of the edits) not knowing
    // which cells were recalculated, so its save wrote the old cached values again (#1077).
    let original = workbook("2", true);
    let edited = edit_a1(&original, "7");
    let snap = edited.host().capture(&[EditScope::Refs]).expect("capture");
    let mut host = XlsxHost::open(&original).unwrap();
    host.restore(&snap).expect("restore");
    let saved = save_xlsx(&host, &original).unwrap();
    assert_eq!(values(&saved), full_recalc(&saved));
    assert!(part(&saved, "xl/worksheets/sheet3.xml").contains("<v>29</v>"));
    // Only what differs is rewritten: the formulas that recalculate to the same value keep their part.
    let same = "xl/worksheets/sheet4.xml";
    assert_eq!(part(&saved, same), part(&original, same));
}

/// Sheet2 holds two dynamic-array formulas: one whose values depend on Sheet1!A2 (fixed shape)
/// and one whose length is Sheet1!A3. The workbook is saved by this writer, so the spills carry
/// the `cm` metadata Excel would write.
fn spill_workbook() -> Vec<u8> {
    let base = workbook("2", true);
    let mut s = EditorSession::open(&base).unwrap();
    for (row, col, text) in [
        (4, 0, "=SEQUENCE(3)*Sheet1!A2"),
        (4, 2, "=SEQUENCE(Sheet1!A3)"),
    ] {
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 1, "row": row, "col": col, "text": text }),
        )
        .unwrap();
    }
    s.save(&base).unwrap()
}

fn edit_cell(bytes: &[u8], row: u32, text: &str) -> (EditorSession, Vec<u8>) {
    let mut s = EditorSession::open(bytes).unwrap();
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": row, "col": 0, "text": text }),
    )
    .unwrap();
    let saved = s.save(bytes).unwrap();
    (s, saved)
}

/// The part with every cached value dropped: what is left must be unchanged by a value patch.
fn without_values(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<v>") {
        out.push_str(&rest[..at]);
        rest = &rest[rest[at..].find("</v>").map_or(rest.len(), |e| at + e + 4)..];
    }
    out.push_str(rest);
    out
}

#[test]
fn a_spill_whose_values_change_is_patched_in_place() {
    // Catches: a dynamic array's cached values staying stale on an untouched sheet, or the patch
    // rewriting its `ref` / metadata when only the values moved.
    let book = spill_workbook();
    let before = part(&book, "xl/worksheets/sheet2.xml");
    assert!(before.contains("ref=\"A5:A7\"") && before.contains("ref=\"C5:C8\""));
    let (session, saved) = edit_cell(&book, 1, "5");
    let after = part(&saved, "xl/worksheets/sheet2.xml");
    assert!(after.contains("ref=\"A5:A7\"") && after.contains("ref=\"C5:C8\""));
    assert_eq!(without_values(&after), without_values(&before));
    assert_ne!(after, before);
    // The spilled cells carry the new values too (SEQUENCE(3) * 5).
    assert!(
        after.contains("<c r=\"A6\"><v>10</v></c>") && after.contains("<c r=\"A7\"><v>15</v></c>")
    );
    assert_eq!(values(&saved), full_recalc(&saved));
    assert_eq!(values(&saved), host_values(session.host()));
}

#[test]
fn a_spill_that_changes_shape_is_rendered_and_matches_a_full_recalculation() {
    // Catches: a spill that grows keeping its old `ref` and missing the new cells, which a reader
    // that does not calculate would show as a shorter list.
    let book = spill_workbook();
    let (session, saved) = edit_cell(&book, 2, "6");
    let after = part(&saved, "xl/worksheets/sheet2.xml");
    assert!(after.contains("ref=\"C5:C10\""), "{after}");
    assert!(after.contains("<c r=\"C10\"><v>6</v></c>"));
    assert_eq!(values(&saved), full_recalc(&saved));
    assert_eq!(values(&saved), host_values(session.host()));
}

#[test]
fn a_save_before_the_idle_build_finishes_patches_untouched_sheets() {
    // Catches: dependents calculated by the deferred path (edits taken during the idle build, flushed
    // by `save_settled`) not being recorded for the save, so untouched sheets kept old cached values.
    // Enough filler cells that a zero-budget slice cannot finish the build.
    let original = workbook_with("2", true, 5000);
    let mut s = EditorSession::open(&original).unwrap();
    let _ = s.warm_calc(std::time::Duration::ZERO);
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 0, "text": "7" }),
    )
    .unwrap();
    assert!(s.calc_pending(), "the edit must be taken during the build");
    let saved = s.save_settled(&original).unwrap();
    assert_eq!(values(&saved), full_recalc(&saved));
    assert!(part(&saved, "xl/worksheets/sheet3.xml").contains("<v>29</v>"));
}
