// SPDX-License-Identifier: MIT
use super::*;
use crate::address::parse_range;
use crate::editor::{EditorSession, SelectionTarget};
use crate::model::CellStyle;

/// cells_1k with sheet 0 emptied; its bytes are returned for the save round trips.
fn session() -> (Vec<u8>, EditorSession) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
    let bytes = std::fs::read(path).expect("fixture");
    let mut s = EditorSession::open(&bytes).expect("open");
    let host = s.host_mut();
    host.carried = Some(Default::default());
    let sheet = host.sheet_mut(0).expect("sheet");
    sheet.replace_cells(Vec::new());
    sheet.conditional_formats.clear();
    sheet.data_validations.clear();
    sheet.hyperlinks.clear();
    sheet.notes.clear();
    sheet.drawings.clear();
    sheet.merges.clear();
    (bytes, s)
}

fn at(a1: &str) -> CellAddress {
    parse_range(a1).expect("address").start
}

fn put(s: &mut EditorSession, a1: &str, text: &str) {
    let a = at(a1);
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": a.row, "col": a.col, "text": text }),
    )
    .expect("write");
}

fn input(s: &EditorSession, a1: &str) -> String {
    let a = at(a1);
    s.input_text(0, a.row, a.col)
}

fn style_of(s: &EditorSession, a1: &str) -> CellStyle {
    let a = at(a1);
    let ws = s.host().sheet(0).expect("sheet");
    style_at(
        &s.host().workbook.styles,
        super::super::cells::cell_style_id(ws, a.row, a.col),
    )
    .clone()
}

/// The format of a cell nothing formats.
fn plain(s: &EditorSession) -> CellStyle {
    style_at(&s.host().workbook.styles, None).clone()
}

fn history(s: &mut EditorSession, id: &str) {
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect("history step");
}

/// The in-workbook copy of `range`, as the host puts it on the clipboard.
fn copy(s: &EditorSession, range: &str) -> Value {
    capture_clip(
        s.host(),
        0,
        &parse_range(range).expect("range"),
        CLIP_CELL_CAP,
    )
    .expect("capture")
    .expect("a block with a snapshot")
}

fn paste(s: &mut EditorSession, clip: &Value, mode: &str, at_a1: &str) -> Result<(), EditError> {
    let a = at(at_a1);
    s.apply_raw(
        "pasteCells",
        json!({ "sheet": 0, "row": a.row, "col": a.col, "mode": mode, "clip": clip }),
    )
}

/// A formatted block: B2:C3 holds a number, a formula, text and a number, in bold with a fill, a border and a
/// number format. B5:C5 is merged, a validation covers B2:B3 and a rule highlights B2:B3.
fn formatted() -> (Vec<u8>, EditorSession) {
    let (bytes, mut s) = session();
    put(&mut s, "B2", "5");
    put(&mut s, "B3", "=B2*2");
    put(&mut s, "C2", "note");
    put(&mut s, "C3", "7");
    s.apply_raw(
        "applyStyle",
        json!({
            "sheet": 0,
            "range": "B2:C3",
            "patch": {
                "font": { "bold": true },
                "fill": { "type": "pattern", "pattern": "solid", "fgColor": { "rgb": "FFFFFF00" } },
                "numFmt": "0.00",
                "border": { "bottom": { "style": "thin" } },
            },
        }),
    )
    .expect("style");
    s.apply_raw("mergeCells", json!({ "sheet": 0, "range": "B5:C5" }))
        .expect("merge");
    s.apply_raw(
        "setDataValidation",
        json!({ "sheet": 0, "sqref": "B2:B3", "spec": { "type": "whole", "operator": "between", "formula1": "1", "formula2": "9" } }),
    )
    .expect("validation");
    s.apply_raw(
        "addConditionalFormat",
        json!({
            "sheet": 0,
            "range": "B2:B3",
            "rule": { "kind": "greaterThan", "values": ["4"], "style": "light-red", "stopIfTrue": false },
        }),
    )
    .expect("conditional format");
    (bytes, s)
}

fn merges(host: &XlsxHost) -> Vec<String> {
    host.sheet(0)
        .expect("sheet")
        .merges
        .iter()
        .map(format_range)
        .collect()
}

fn validations(host: &XlsxHost) -> Vec<String> {
    host.sheet(0)
        .expect("sheet")
        .data_validations
        .iter()
        .map(|r| {
            let area = r
                .ranges
                .iter()
                .map(format_range)
                .collect::<Vec<_>>()
                .join(" ");
            format!(
                "{area}|{}|{:?}|{:?}",
                r.validation_type, r.formula1, r.formula2
            )
        })
        .collect()
}

fn rules(host: &XlsxHost) -> Vec<String> {
    host.sheet(0)
        .expect("sheet")
        .conditional_formats
        .iter()
        .map(|b| {
            b.ranges
                .iter()
                .map(format_range)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

#[test]
fn catches_in_workbook_paste_dropping_formats_merges_validations_and_rules() {
    // Catches: #778, Ctrl+C then Ctrl+V inside the workbook pasting the text only: the bold, fill, number format and
    // border, the merge, the data validation and the conditional format of the source stayed behind, and the formula
    // read the source's cells instead of shifting with the paste.
    let (bytes, mut s) = formatted();
    let source = style_of(&s, "B2");
    assert_ne!(source, plain(&s), "the fixture formats B2");
    let clip = copy(&s, "B2:C3");
    paste(&mut s, &clip, "all", "E7").expect("paste");
    assert_eq!(input(&s, "E7"), "5");
    assert_eq!(
        input(&s, "E8"),
        "=E7*2",
        "relative references shift with the paste"
    );
    assert_eq!(input(&s, "F7"), "note");
    for (from, to) in [("B2", "E7"), ("B3", "E8"), ("C2", "F7"), ("C3", "F8")] {
        assert_eq!(
            style_of(&s, to),
            style_of(&s, from),
            "{to} takes the format of {from}"
        );
    }
    assert_eq!(style_of(&s, "F7").num_fmt, source.num_fmt);
    assert_eq!(
        validations(s.host()),
        [
            "B2:B3|whole|Some(\"1\")|Some(\"9\")",
            "E7:E8|whole|Some(\"1\")|Some(\"9\")"
        ]
    );
    assert_eq!(rules(s.host()), ["B2:B3 E7:E8"]);

    // A copied merge comes with the block.
    let clip = copy(&s, "B5:C5");
    paste(&mut s, &clip, "all", "E10").expect("paste merge");
    assert_eq!(merges(s.host()), ["B5:C5", "E10:F10"]);

    // The whole paste is one undo step, and survives a save.
    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(merges(&reopened), ["B5:C5", "E10:F10"]);
    assert_eq!(validations(&reopened), validations(s.host()));
    // (The fixture's own rule over B1:T10 comes back from the file's markup, which the test session only cleared in the model.)
    assert!(
        rules(&reopened).contains(&"B2:B3 E7:E8".to_owned()),
        "{:?}",
        rules(&reopened)
    );
    let ws = reopened.sheet(0).expect("sheet");
    let a = at("E7");
    assert_eq!(
        style_at(
            &reopened.workbook.styles,
            super::super::cells::cell_style_id(ws, a.row, a.col)
        ),
        &source
    );
    history(&mut s, "edit.undo");
    assert!(merges(s.host()) == ["B5:C5"]);
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, "E7"), "");
    assert_eq!(style_of(&s, "E7"), plain(&s));
    assert_eq!(
        validations(s.host()),
        ["B2:B3|whole|Some(\"1\")|Some(\"9\")"]
    );
    assert_eq!(rules(s.host()), ["B2:B3"]);
    history(&mut s, "edit.redo");
    assert_eq!(input(&s, "E8"), "=E7*2");
}

#[test]
fn catches_paste_formatting_changing_values_or_taking_more_than_one_undo_step() {
    // Catches: #778, Paste Formatting writing the copied values or validations over the target (it is formats, merges
    // and conditional formats only), and taking more than one undo step.
    let (bytes, mut s) = formatted();
    put(&mut s, "E7", "keep");
    put(&mut s, "E8", "=1+1");
    let clip = copy(&s, "B2:C3");
    paste(&mut s, &clip, "formats", "E7").expect("paste formatting");
    assert_eq!(input(&s, "E7"), "keep");
    assert_eq!(input(&s, "E8"), "=1+1");
    assert_eq!(style_of(&s, "E7"), style_of(&s, "B2"));
    assert_eq!(style_of(&s, "F8"), style_of(&s, "C3"));
    assert_eq!(
        validations(s.host()),
        ["B2:B3|whole|Some(\"1\")|Some(\"9\")"]
    );
    assert_eq!(rules(s.host()), ["B2:B3 E7:E8"]);
    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    let ws = reopened.sheet(0).expect("sheet");
    let a = at("E7");
    assert_eq!(
        style_at(
            &reopened.workbook.styles,
            super::super::cells::cell_style_id(ws, a.row, a.col)
        ),
        &style_of(&s, "B2")
    );
    history(&mut s, "edit.undo");
    assert_eq!(style_of(&s, "E7"), plain(&s));
    assert_eq!(input(&s, "E7"), "keep");
    assert_eq!(rules(s.host()), ["B2:B3"]);
}

#[test]
fn catches_paste_options_repaste_leaving_the_first_paste_on_the_undo_stack() {
    // Catches: #778, choosing Formatting from Paste Options after a paste adding a second undo step (undo then
    // brought back the first paste), or leaving the first paste's cells in place.
    let (_, mut s) = formatted();
    put(&mut s, "H1", "before");
    let clip = copy(&s, "B2:C3");
    paste(&mut s, &clip, "all", "E7").expect("paste");
    // What the host does for a choice: take the paste back, then write the chosen one.
    history(&mut s, "edit.undo");
    paste(&mut s, &clip, "formats", "E7").expect("re-paste as formatting");
    assert_eq!(input(&s, "E7"), "", "the formats-only paste wrote no value");
    assert_eq!(style_of(&s, "E7"), style_of(&s, "B2"));
    history(&mut s, "edit.undo");
    assert_eq!(style_of(&s, "E7"), plain(&s));
    assert_eq!(input(&s, "E7"), "");
    assert_eq!(input(&s, "H1"), "before");
    // The next undo reaches the edits made before the copy, not a leftover paste.
    history(&mut s, "edit.undo");
    assert_eq!(
        rules(s.host()),
        ["B2:B3"],
        "undo steps back past the paste, one step each"
    );
    assert_eq!(merges(s.host()), ["B5:C5"]);
}

#[test]
fn catches_refused_paste_changing_anything() {
    // Catches: #778, a paste refused part-way (here a merge it would cut) leaving the cells it had already written.
    let (bytes, mut s) = formatted();
    let clip = copy(&s, "B2:C3");
    let before = s.save(&bytes).expect("save");
    let err = paste(&mut s, &clip, "all", "C5").expect_err("cuts the merge B5:C5");
    assert!(err.to_string().contains("paste_cells_merge"), "{err}");
    assert_eq!(s.save(&bytes).expect("save"), before);
    assert_eq!(input(&s, "C5"), "");
    let err = paste(&mut s, &clip, "all", "XFD1").expect_err("off the sheet");
    assert!(err.to_string().contains("paste_cells_off_sheet"), "{err}");
}

fn move_session() -> (Vec<u8>, EditorSession) {
    let (bytes, mut s) = session();
    s.apply_raw("addSheet", json!({ "name": "Other" }))
        .expect("sheet");
    put(&mut s, "B2", "3");
    put(&mut s, "B3", "4");
    put(&mut s, "A1", "=SUM(B2:B3)");
    put(&mut s, "A2", "=B2+B3");
    let o = at("A1");
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 1, "row": o.row, "col": o.col, "text": "=Sheet1!B2*10" }),
    )
    .expect("other sheet");
    (bytes, s)
}

fn mv(s: &mut EditorSession, range: &str, to: &str) -> Result<(), EditError> {
    let a = at(to);
    s.apply_raw(
        "moveCells",
        json!({ "sheet": 0, "range": range, "row": a.row, "col": a.col }),
    )
}

#[test]
fn catches_drag_move_leaving_dependents_pointing_at_the_old_cells() {
    // Catches: #778, a drag-move written as a copy plus a clear: formulas that read the dragged cells (on the sheet and
    // on another sheet) kept pointing at the emptied cells, and the move took more than one undo step.
    let (bytes, mut s) = move_session();
    mv(&mut s, "B2:B3", "D2").expect("move");
    assert_eq!(input(&s, "A1"), "=SUM(D2:D3)");
    assert_eq!(input(&s, "A2"), "=D2+D3");
    assert_eq!(s.input_text(1, 0, 0), "=Sheet1!D2*10");
    assert_eq!(input(&s, "D2"), "3");
    assert_eq!(input(&s, "B2"), "");
    let saved = s.save(&bytes).expect("save");
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(reopened.input_text(0, 0, 0), "=SUM(D2:D3)");
    assert_eq!(reopened.input_text(1, 0, 0), "=Sheet1!D2*10");
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, "A1"), "=SUM(B2:B3)");
    assert_eq!(s.input_text(1, 0, 0), "=Sheet1!B2*10");
    assert_eq!(input(&s, "B2"), "3");
    assert_eq!(input(&s, "D2"), "");
}

#[test]
fn catches_ctrl_drag_copy_moving_the_source_or_rewriting_dependents() {
    // Catches: #778, Ctrl+drag running the move: the source cells vanished and the formulas that read them followed
    // them. A copy leaves the source and its dependents alone and shifts the copied formulas.
    let (bytes, mut s) = move_session();
    put(&mut s, "C2", "=B2+1");
    let clip = copy(&s, "B2:C2");
    paste(&mut s, &clip, "all", "B6").expect("copy");
    assert_eq!(input(&s, "B2"), "3");
    assert_eq!(input(&s, "A1"), "=SUM(B2:B3)");
    assert_eq!(s.input_text(1, 0, 0), "=Sheet1!B2*10");
    assert_eq!(input(&s, "B6"), "3");
    assert_eq!(input(&s, "C6"), "=B6+1");
    let saved = s.save(&bytes).expect("save");
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(reopened.input_text(0, 5, 2), "=B6+1");
    assert_eq!(reopened.input_text(0, 0, 0), "=SUM(B2:B3)");
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, "B6"), "");
}

#[test]
fn catches_refused_move_changing_cells_formulas_or_the_undo_stack() {
    // Catches: #778, a drag onto a merge it would cut (the engine refuses) leaving cells moved or formulas rewritten
    // before the refusal, or adding an undo step for nothing.
    let (bytes, mut s) = move_session();
    s.apply_raw("mergeCells", json!({ "sheet": 0, "range": "D2:E2" }))
        .expect("merge");
    let before = s.save(&bytes).expect("save");
    let err = mv(&mut s, "B2:B3", "E2").expect_err("lands on half of the merge D2:E2");
    assert!(err.to_string().contains("move_cells_merge"), "{err}");
    assert_eq!(s.save(&bytes).expect("save"), before);
    assert_eq!(input(&s, "A1"), "=SUM(B2:B3)");
    assert_eq!(input(&s, "B2"), "3");
    // The one undo step still undoes the merge, not a phantom move.
    history(&mut s, "edit.undo");
    assert!(merges(s.host()).is_empty());
    assert_eq!(input(&s, "B2"), "3");
}

/// `paste` with the selection's size: Excel fills a selection that is a whole multiple of the copied block.
fn paste_filling(
    s: &mut EditorSession,
    clip: &Value,
    at_a1: &str,
    rows: u32,
    cols: u32,
) -> Result<(), EditError> {
    let a = at(at_a1);
    s.apply_raw(
        "pasteCells",
        json!({
            "sheet": 0, "row": a.row, "col": a.col, "mode": "all", "clip": clip,
            "fill": { "rows": rows, "cols": cols },
        }),
    )
}

#[test]
fn catches_paste_over_a_larger_selection_writing_one_copy_or_tiling_with_stale_references() {
    // Catches: #778, a copied cell pasted over a larger selection writing only the first cell (Excel fills the
    // selection), a tile whose formula still reads the first tile's neighbours, merges that are not repeated, a
    // selection that is not a whole multiple of the block being tiled anyway, and a fill that takes more than one
    // undo step.
    let (bytes, mut s) = formatted();
    let clip = copy(&s, "B3:B3");
    paste_filling(&mut s, &clip, "E7", 4, 1).expect("fill");
    for (row, want) in [(7, "=E6*2"), (8, "=E7*2"), (9, "=E8*2"), (10, "=E9*2")] {
        let cell = format!("E{row}");
        assert_eq!(input(&s, &cell), want, "{cell} reads its own neighbour");
        assert_eq!(
            style_of(&s, &cell),
            style_of(&s, "B3"),
            "{cell} is formatted"
        );
    }
    assert_eq!(input(&s, "E11"), "", "the fill stops at the selection");

    // A merge is repeated with each copy.
    let clip = copy(&s, "B5:C5");
    paste_filling(&mut s, &clip, "H1", 3, 2).expect("fill merge");
    let all = merges(s.host());
    for m in ["H1:I1", "H2:I2", "H3:I3"] {
        assert!(all.contains(&m.to_owned()), "{m} in {all:?}");
    }

    // 3 rows is not a whole number of 2-row blocks: one copy at the top-left cell, as Excel does.
    let clip = copy(&s, "B2:C3");
    paste_filling(&mut s, &clip, "K1", 3, 2).expect("not a multiple");
    assert_eq!(input(&s, "K1"), "5");
    assert_eq!(input(&s, "K3"), "", "no second tile");

    let saved = s.save(&bytes).expect("save");
    let reopened = EditorSession::open(&saved).expect("reopen");
    assert_eq!(reopened.input_text(0, 9, 4), "=E9*2");
    assert!(merges(reopened.host()).contains(&"H3:I3".to_owned()));

    // One undo step each.
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, "K1"), "");
    history(&mut s, "edit.undo");
    assert!(!merges(s.host()).contains(&"H1:I1".to_owned()));
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, "E7"), "");
    assert_eq!(input(&s, "E10"), "");
    assert_eq!(style_of(&s, "E10"), plain(&s));
}

/// cells_1k with, in its sheet part, an expression rule over B2:B10 (`C2>5`), and a second sheet `Other`.
fn markup_session() -> (Vec<u8>, EditorSession) {
    let original = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx"),
    )
    .expect("fixture");
    let mut package = nitro_xml_opc::opc::Package::open(&original).expect("package");
    let xml = package
        .text("xl/worksheets/sheet1.xml")
        .expect("read")
        .expect("sheet part")
        .to_owned();
    let from = xml.find("<conditionalFormatting").expect("source CF");
    let to = xml.find("</conditionalFormatting>").expect("source CF end")
        + "</conditionalFormatting>".len();
    let extra = "<conditionalFormatting sqref=\"B2:B10\"><cfRule type=\"expression\" priority=\"1\"><formula>C2&gt;5</formula></cfRule></conditionalFormatting>";
    let patched = format!("{}{extra}{}", &xml[..from], &xml[to..]);
    let mut writer = nitro_xml_opc::write::PackageWriter::open(&original).expect("writer");
    writer.replace("xl/worksheets/sheet1.xml", patched.into_bytes());
    let bytes = writer.finish().expect("finish");
    let mut s = EditorSession::open(&bytes).expect("open");
    s.host_mut().carried = Some(Default::default());
    s.apply_raw("addSheet", json!({ "name": "Other" }))
        .expect("add sheet");
    (bytes, s)
}

/// The expression rules of a sheet as `area|formula`.
fn expression_rules(host: &XlsxHost, sheet: u32) -> Vec<String> {
    host.sheet(sheet)
        .expect("sheet")
        .conditional_formats
        .iter()
        .flat_map(|b| {
            let area = b
                .ranges
                .iter()
                .map(format_range)
                .collect::<Vec<_>>()
                .join(" ");
            b.rules.iter().filter_map(move |r| match r {
                crate::model::ConditionalRule::Expression { formula, .. } => {
                    Some(format!("{area}|{formula}"))
                }
                _ => None,
            })
        })
        .collect()
}

#[test]
fn catches_cross_sheet_paste_refused_or_dropping_the_conditional_format_of_the_copied_cells() {
    // Catches: #778, a copy of cells under a conditional format pasted onto another sheet being refused (it was) or
    // arriving without the rule; the rule over the target with the source's formula unshifted (it reads the cells of
    // the source's neighbours, not the target's), the source sheet losing its rule, the rule not surviving a save, or
    // the paste taking more than one undo step.
    let (bytes, mut s) = markup_session();
    let clip = capture_clip(
        s.host(),
        0,
        &parse_range("B4:B6").expect("range"),
        CLIP_CELL_CAP,
    )
    .expect("capture")
    .expect("snapshot");
    let a = at("D2");
    s.apply_raw(
        "pasteCells",
        json!({ "sheet": 1, "row": a.row, "col": a.col, "mode": "all", "clip": clip }),
    )
    .expect("a paste of cells with a rule onto another sheet is allowed");
    assert_eq!(expression_rules(s.host(), 1), ["D2:D4|E2>5"]);
    assert_eq!(
        expression_rules(s.host(), 0),
        ["B2:B10|C2>5"],
        "a copy leaves the source's rule whole"
    );

    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(expression_rules(&reopened, 1), ["D2:D4|E2>5"]);
    assert_eq!(expression_rules(&reopened, 0), ["B2:B10|C2>5"]);
    let landed = nitro_xml_opc::opc::Package::open(&saved)
        .expect("package")
        .text("xl/worksheets/sheet2.xml")
        .expect("read")
        .expect("sheet part")
        .to_owned();
    assert!(landed.contains("sqref=\"D2:D4\""), "{landed}");
    assert!(landed.contains("<formula>E2&gt;5</formula>"), "{landed}");

    history(&mut s, "edit.undo");
    assert!(expression_rules(s.host(), 1).is_empty(), "one undo");
    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert!(expression_rules(&reopened, 1).is_empty());
    assert_eq!(expression_rules(&reopened, 0), ["B2:B10|C2>5"]);
}

fn paste_across(s: &mut EditorSession, range: &str, sheet: u32, at_a1: &str) {
    let clip = capture_clip(
        s.host(),
        0,
        &parse_range(range).expect("range"),
        CLIP_CELL_CAP,
    )
    .expect("capture")
    .expect("snapshot");
    let a = at(at_a1);
    s.apply_raw(
        "pasteCells",
        json!({ "sheet": sheet, "row": a.row, "col": a.col, "mode": "all", "clip": clip }),
    )
    .expect("paste across");
}

#[test]
fn catches_copy_replayed_out_of_order_after_a_sheet_delete_drops_earlier_shifts() {
    // Catches: #778, a copy recorded after a row insert on a sheet that is deleted later keeping its old position in
    // the shift log: once that insert is dropped the copy is replayed after the insert on the target sheet, so the
    // pasted rule is saved over D2:D4 instead of where the cells are after the insert, D4:D6. (The formula is not
    // checked: a rule's relative references do not follow an insert for any rule in this editor, pasted or not.)
    let (bytes, mut s) = markup_session();
    s.apply_raw("addSheet", json!({ "name": "Third" }))
        .expect("add sheet");
    s.apply_raw("insertRows", json!({ "sheet": 1, "at": 0, "count": 1 }))
        .expect("insert on the sheet deleted later");
    paste_across(&mut s, "B4:B6", 2, "D2");
    s.apply_raw("insertRows", json!({ "sheet": 2, "at": 0, "count": 2 }))
        .expect("insert on the target after the paste");
    s.apply_raw("deleteSheet", json!({ "index": 1 }))
        .expect("delete the sheet in between");

    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    let areas: Vec<String> = expression_rules(&reopened, 1)
        .iter()
        .map(|r| r.split('|').next().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(areas, ["D4:D6"]);
    assert_eq!(expression_rules(&reopened, 0), ["B2:B10|C2>5"]);
}

#[test]
fn catches_deleting_the_source_sheet_losing_the_rules_pasted_from_it() {
    // Catches: #778, Delete Sheet on the sheet conditional formats were copied from dropping the record of the copy,
    // so the target sheet saved without the pasted rules and no message said so (then, for a while, the delete refused).
    let (bytes, mut s) = markup_session();
    paste_across(&mut s, "B4:B6", 1, "D2");
    s.apply_raw("deleteSheet", json!({ "index": 0 }))
        .expect("the pasted rules stand on their own");
    assert_eq!(expression_rules(s.host(), 0), ["D2:D4|E2>5"]);
    let saved = s.save(&bytes).expect("save");
    let host = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(expression_rules(&host, 0), ["D2:D4|E2>5"]);
}

#[test]
fn catches_undone_paste_leaving_the_sheet_marked_as_having_edited_conditional_formats() {
    // Catches: #778, Ctrl+V then Undo, then Ctrl+X / Ctrl+V of cells under a file's conditional format refused with
    // "conditional formats were edited in this session": the paste authored the rule, undo emptied its edits but the
    // sheet stayed marked, so the cut-paste, a drag-move and row inserts of that sheet were refused for good.
    let (bytes, mut s) = markup_session();
    let clip = copy(&s, "B4:B6");
    paste(&mut s, &clip, "all", "D4").expect("paste");
    history(&mut s, "edit.undo");
    assert_eq!(rules(s.host()), ["B2:B10"], "the undo takes the rule back");
    mv(&mut s, "B2:B3", "H2").expect("the sheet is back to the file's own conditional formats");
    s.apply_raw("insertRows", json!({ "sheet": 0, "at": 0, "count": 1 }))
        .expect("and so is a shift");
    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert!(
        !rules(&reopened).is_empty(),
        "the rules survive the save: {:?}",
        rules(&reopened)
    );
}

// ---- Paste Special ----

fn special(
    s: &mut EditorSession,
    clip: &Value,
    at_a1: &str,
    options: Value,
) -> Result<(), EditError> {
    let a = at(at_a1);
    let mut args = json!({ "sheet": 0, "row": a.row, "col": a.col, "clip": clip });
    for (key, value) in options.as_object().expect("options") {
        args[key] = value.clone();
    }
    s.apply_raw("pasteCells", args)
}

fn shown(s: &EditorSession, a1: &str) -> String {
    let a = at(a1);
    let ws = s.host().sheet(0).expect("sheet");
    match super::super::cells::get_cell(ws, a.row, a.col).map(|c| value_of(&c.value)) {
        None | Some(CellValue::Blank) => String::new(),
        Some(CellValue::Number(n)) => n.to_string(),
        Some(CellValue::Text(t)) => t,
        Some(CellValue::Bool(b)) => b.to_string(),
        Some(CellValue::Error(e)) => e,
    }
}

#[test]
fn catches_paste_values_keeping_only_the_shown_digits_or_a_formula() {
    let (_, mut s) = session();
    put(&mut s, "A1", "=1/3");
    s.apply_raw(
        "applyStyle",
        json!({ "sheet": 0, "range": "A1", "patch": { "numFmt": "0%" } }),
    )
    .expect("style");
    let clip = copy(&s, "A1");
    special(&mut s, &clip, "C1", json!({ "mode": "values" })).expect("values");
    assert_eq!(shown(&s, "C1"), (1.0_f64 / 3.0).to_string());
    assert!(!input(&s, "C1").starts_with('='));
    assert_eq!(style_of(&s, "C1").num_fmt, "General");
    special(
        &mut s,
        &clip,
        "D1",
        json!({ "mode": "valuesNumberFormats" }),
    )
    .expect("numbers");
    assert_eq!(style_of(&s, "D1").num_fmt, "0%");
    history(&mut s, "edit.undo");
    history(&mut s, "edit.undo");
    assert_eq!(
        (shown(&s, "C1"), shown(&s, "D1")),
        (String::new(), String::new())
    );
}

#[test]
fn catches_no_borders_losing_the_target_s_own_borders_or_the_rest_of_the_look() {
    let (_, mut s) = formatted();
    s.apply_raw(
        "applyStyle",
        json!({ "sheet": 0, "range": "E10", "patch": { "border": { "left": { "style": "thick" } } } }),
    )
    .expect("border");
    let own = style_of(&s, "E10").border;
    let clip = copy(&s, "B2:C3");
    special(&mut s, &clip, "E10", json!({ "mode": "noBorders" })).expect("paste");
    let got = style_of(&s, "E10");
    let source = style_of(&s, "B2");
    assert_eq!(got.border, own);
    assert_eq!(
        (got.font, got.fill, got.num_fmt),
        (source.font, source.fill, source.num_fmt)
    );
    assert_eq!(style_of(&s, "F11").border, plain(&s).border);
    assert_eq!(input(&s, "E11"), "=E10*2");
    assert!(validations(s.host()).iter().any(|v| v.contains("E10:E11")));
}

#[test]
fn catches_column_widths_left_behind_or_kept_after_undo() {
    let (_, mut s) = session();
    put(&mut s, "A1", "5");
    s.apply_raw(
        "setColumnWidth",
        json!({ "sheet": 0, "cols": [0], "width": 31.5 }),
    )
    .expect("width");
    let width = |s: &EditorSession, col: u32| {
        s.host()
            .sheet(0)
            .expect("sheet")
            .columns
            .iter()
            .find(|c| col >= c.min && col <= c.max)
            .and_then(|c| c.width)
    };
    let (e0, f0) = (width(&s, 4), width(&s, 5));
    let clip = copy(&s, "A1:B1");
    special(
        &mut s,
        &clip,
        "E3",
        json!({ "mode": "all", "keepColumnWidths": true }),
    )
    .expect("paste");
    assert_eq!((width(&s, 4), width(&s, 5)), (Some(31.5), width(&s, 1)));
    assert_eq!(shown(&s, "E3"), "5");
    history(&mut s, "edit.undo");
    assert_eq!((width(&s, 4), width(&s, 5)), (e0, f0));
    assert_eq!(shown(&s, "E3"), "");
    special(&mut s, &clip, "E3", json!({ "mode": "columnWidths" })).expect("widths only");
    assert_eq!(width(&s, 4), Some(31.5));
    assert_eq!(shown(&s, "E3"), "");
}

#[test]
fn catches_paste_link_writing_values_or_the_wrong_reference() {
    let (_, mut s) = session();
    s.apply_raw("addSheet", json!({ "name": "Q1 plan" }))
        .expect("sheet");
    put(&mut s, "A1", "5");
    put(&mut s, "A2", "=A1*3");
    put(&mut s, "B1", "12/25/2026");
    let clip = copy(&s, "A1:B2");
    special(&mut s, &clip, "D4", json!({ "mode": "link" })).expect("link");
    assert_eq!(input(&s, "D4"), "=A1");
    assert_eq!(input(&s, "D5"), "=A2");
    assert_eq!(shown(&s, "D5"), "15");
    // A linked date reads as a date.
    assert_eq!(style_of(&s, "E4").num_fmt, style_of(&s, "B1").num_fmt);
    put(&mut s, "A1", "7");
    assert_eq!(
        (shown(&s, "D4"), shown(&s, "D5")),
        ("7".into(), "21".into())
    );
    // One cell links with a fixed reference, and fills a selection.
    let one = copy(&s, "A2");
    special(
        &mut s,
        &one,
        "G1",
        json!({ "mode": "link", "fill": { "rows": 2, "cols": 1 } }),
    )
    .expect("one");
    assert_eq!(
        (input(&s, "G1"), input(&s, "G2")),
        ("=$A$2".into(), "=$A$2".into())
    );
    // Another sheet's name goes in front, quoted when it needs it.
    let last = s.host().sheets.len() as u32 - 1;
    let a = json!({ "sheet": last, "row": 0, "col": 0, "clip": one, "mode": "link" });
    s.apply_raw("pasteCells", a).expect("across");
    assert!(s.input_text(last, 0, 0).ends_with("!$A$2"));
    let err = special(&mut s, &clip, "B2", json!({ "mode": "link" })).expect_err("itself");
    assert!(
        err.to_string().contains("link cells to themselves"),
        "{err}"
    );
}

#[test]
fn catches_operations_replacing_the_target_or_losing_its_formula() {
    let (_, mut s) = session();
    for (a1, text) in [
        ("A1", "-1"),
        ("C1", "100"),
        ("C2", "=C1*2"),
        ("C3", "text"),
        ("C5", "8"),
        ("E1", "4"),
        ("E2", "=E1+1"),
    ] {
        put(&mut s, a1, text);
    }
    let one = copy(&s, "A1");
    let fill = json!({ "rows": 5, "cols": 1 });
    special(
        &mut s,
        &one,
        "C1",
        json!({ "mode": "values", "operation": "multiply", "fill": fill }),
    )
    .expect("multiply");
    assert_eq!(input(&s, "C1"), "-100");
    assert_eq!(input(&s, "C2"), "=(C1*2)*-1");
    assert_eq!(shown(&s, "C2"), "200");
    assert_eq!(input(&s, "C3"), "text");
    assert_eq!(shown(&s, "C4"), "0");
    assert_eq!(shown(&s, "C5"), "-8");
    history(&mut s, "edit.undo");
    assert_eq!(
        (input(&s, "C1"), input(&s, "C2")),
        ("100".into(), "=C1*2".into())
    );
    let block = copy(&s, "E1:E2");
    special(
        &mut s,
        &block,
        "C1",
        json!({ "mode": "formulas", "operation": "add" }),
    )
    .expect("add");
    assert_eq!(input(&s, "C1"), "104");
    assert_eq!(input(&s, "C2"), "=(C1*2)+(C1+1)");
    put(&mut s, "A1", "0");
    let zero = copy(&s, "A1");
    special(
        &mut s,
        &zero,
        "C5",
        json!({ "mode": "values", "operation": "divide" }),
    )
    .expect("divide");
    assert_eq!(shown(&s, "C5"), "#DIV/0!");
}

#[test]
fn catches_skip_blanks_wiping_the_target() {
    let (_, mut s) = session();
    put(&mut s, "A1", "1");
    put(&mut s, "A3", "3");
    put(&mut s, "C2", "keep");
    let clip = copy(&s, "A1:A3");
    special(
        &mut s,
        &clip,
        "C1",
        json!({ "mode": "all", "skipBlanks": true }),
    )
    .expect("skip");
    assert_eq!(
        (shown(&s, "C1"), shown(&s, "C2"), shown(&s, "C3")),
        ("1".into(), "keep".into(), "3".into())
    );
    special(&mut s, &clip, "C1", json!({ "mode": "all" })).expect("all");
    assert_eq!(shown(&s, "C2"), "");
}

#[test]
fn catches_transpose_pointing_formulas_at_the_wrong_cells() {
    let (_, mut s) = session();
    for (a1, text) in [
        ("A1", "1"),
        ("A2", "2"),
        ("A3", "3"),
        ("B1", "=A1*10"),
        ("B2", "=SUM(A1:A2)"),
        ("B3", "=$A$3"),
    ] {
        put(&mut s, a1, text);
    }
    s.apply_raw(
        "applyStyle",
        json!({ "sheet": 0, "range": "B1", "patch": { "font": { "bold": true }, "border": { "bottom": { "style": "thin" } } } }),
    )
    .expect("style");
    let clip = copy(&s, "A1:B3");
    special(
        &mut s,
        &clip,
        "D5",
        json!({ "mode": "all", "transpose": true }),
    )
    .expect("transpose");
    assert_eq!(
        (shown(&s, "D5"), shown(&s, "E5"), shown(&s, "F5")),
        ("1".into(), "2".into(), "3".into())
    );
    assert_eq!(input(&s, "D6"), "=D5*10");
    assert_eq!(input(&s, "E6"), "=SUM(D5:E5)");
    assert_eq!(input(&s, "F6"), "=$A$3");
    assert_eq!(
        (shown(&s, "D6"), shown(&s, "E6"), shown(&s, "F6")),
        ("10".into(), "3".into(), "3".into())
    );
    let look = style_of(&s, "D6");
    assert!(
        look.font.bold == Some(true) && look.border.right.is_some() && look.border.bottom.is_none()
    );
    assert_eq!(
        transpose_formula("=B$3+Data!C:C", (0, 0), (0, 0)),
        "=$C2+Data!3:3"
    );
    assert_eq!(transpose_formula("=A1", (1, 0), (0, 0)), "=#REF!");
}

#[test]
fn catches_a_value_pasted_under_a_merge_or_a_merge_lost_to_paste_values() {
    let (_, mut s) = session();
    put(&mut s, "A1", "5");
    put(&mut s, "B1", "6");
    s.apply_raw("mergeCells", json!({ "sheet": 0, "range": "D1:E1" }))
        .expect("merge");
    let one = copy(&s, "A1");
    special(
        &mut s,
        &one,
        "D1",
        json!({ "mode": "values", "fill": { "rows": 1, "cols": 2 } }),
    )
    .expect("one");
    assert_eq!(
        (shown(&s, "D1"), shown(&s, "E1")),
        ("5".into(), String::new())
    );
    assert_eq!(merges(s.host()), ["D1:E1"]);
    let two = copy(&s, "A1:B1");
    let err = special(&mut s, &two, "D1", json!({ "mode": "values" })).expect_err("two");
    assert!(
        err.to_string()
            .contains("merged cells need to be the same size"),
        "{err}"
    );
    assert_eq!(shown(&s, "D1"), "5");
}

#[test]
fn catches_a_copied_validation_formula_read_from_the_wrong_cell() {
    let (_, mut s) = session();
    s.apply_raw(
        "setDataValidation",
        json!({ "sheet": 0, "sqref": "B2:B9", "spec": { "type": "custom", "formula1": "A2>0" } }),
    )
    .expect("validation");
    let clip = copy(&s, "B5:B6");
    special(&mut s, &clip, "D5", json!({ "mode": "validation" })).expect("validation only");
    let host = s.host();
    let rule = host
        .sheet(0)
        .expect("sheet")
        .data_validations
        .iter()
        .find(|r| r.ranges.iter().any(|x| format_range(x) == "D5:D6"))
        .expect("copied rule");
    assert_eq!(rule.formula1.as_deref(), Some("C5>0"));
}

#[test]
fn catches_array_results_that_cannot_be_pasted_as_values() {
    let (_, mut s) = session();
    put(&mut s, "A1", "=SEQUENCE(3)");
    assert_eq!(shown(&s, "A3"), "3");
    let clip = copy(&s, "A1:A3");
    assert_eq!(clip["array"], true);
    special(&mut s, &clip, "C1", json!({ "mode": "values" })).expect("values");
    assert_eq!((shown(&s, "C1"), shown(&s, "C3")), ("1".into(), "3".into()));
    assert!(special(&mut s, &clip, "E1", json!({ "mode": "formulas" })).is_err());
}

#[test]
fn catches_a_copy_and_paste_in_one_command_not_reading_its_source() {
    let (_, mut s) = session();
    put(&mut s, "A1", "=2+3");
    s.apply_raw(
        "pasteCells",
        json!({ "sheet": 0, "row": 0, "col": 2, "mode": "values", "from": { "sheet": 0, "range": "A1" } }),
    )
    .expect("from");
    assert_eq!(input(&s, "C1"), "5");
}
