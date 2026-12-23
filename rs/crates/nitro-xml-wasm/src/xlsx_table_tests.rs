// SPDX-License-Identifier: MIT
//! Working in a table from the keyboard and the Table Design tab: Tab goes from row to row and adds one at the end, and
//! what the tab shows follows the table under the active cell.
#![cfg(test)]

use nitro_xml_xlsx::address::parse_range;

use crate::handle::Handle;
use crate::xlsx::XlsxState;

const COMPS: &[u8] = include_bytes!("../../../../fixtures/product-test/xlsx/comps.xlsx");

/// A sheet with the table B2:D4 (Item, Price, Qty) and a note in B6, open for editing with B3 selected.
fn sheet() -> Handle {
    let mut h = Handle::new(COMPS.to_vec());
    h.open_document("comps.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    for spec in [
        r#"{"command":"addSheet","name":"T"}"#.to_owned(),
        r#"{"command":"setCellBlock","sheet":SHEET,"row":1,"col":1,"rows":[["Item","Price","Qty"],["Bolt","2","10"],["Nut","3","20"]]}"#.to_owned(),
        r#"{"command":"setCellInput","sheet":SHEET,"row":5,"col":1,"text":"note"}"#.to_owned(),
        r#"{"command":"createTable","sheet":SHEET,"range":"B2:D4","headers":true}"#.to_owned(),
    ] {
        let last = h.xlsx.as_ref().expect("xlsx").workbook.sheets.len() - 1;
        h.apply_edit(&spec.replace("SHEET", &last.to_string()))
            .expect("edit");
    }
    view(&mut h).apply_selection_ref("B3").expect("B3");
    h
}

fn view(h: &mut Handle) -> &mut XlsxState {
    h.xlsx.as_mut().expect("xlsx")
}

fn key(h: &mut Handle, k: &str, shift: bool) -> String {
    h.editor_key(k, false, false, false, shift, false).expect(k);
    view(h).selection_ref_now().expect("selection")
}

/// The Table Design state of the active cell's table, as the grid carries it.
fn state(h: &mut Handle) -> serde_json::Value {
    let x = view(h);
    let edit = x.edit.as_ref().expect("edit");
    let at = x.selection_ref_now().expect("selection");
    let at = parse_range(&at).expect("cell").start;
    let sheet = edit.host().sheets.last().expect("sheet");
    nitro_xml_xlsx::edit::table_design::options_at(sheet, at.row, at.col).unwrap_or_default()
}

fn shown(h: &mut Handle, at: &str) -> String {
    let a = parse_range(at).expect("cell").start;
    let edit = view(h).edit.as_ref().expect("edit");
    let sheet = edit.host().sheets.last().expect("sheet");
    sheet
        .cells
        .iter()
        .find(|c| c.row == a.row && c.col == a.col)
        .map(|c| match &c.value {
            nitro_xml_xlsx::model::DumpCellValue::String(s) => s.to_string(),
            nitro_xml_xlsx::model::DumpCellValue::Number(n) => n.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

#[test]
fn catches_tab_leaving_a_table_at_its_last_column() {
    // Catches: Tab in a table's last column going on into the empty column beside it, no new row from its last cell, and
    // Enter after a run of Tabs not starting the next row.
    let mut h = sheet();
    view(&mut h).apply_selection_ref("D3").expect("D3");
    assert_eq!(key(&mut h, "Tab", false), "B4");
    assert_eq!(key(&mut h, "Tab", true), "D3");
    view(&mut h).apply_selection_ref("D4").expect("D4");
    assert_eq!(key(&mut h, "Tab", false), "B5");
    assert_eq!(state(&mut h)["range"], "B2:D5");
    key(&mut h, "W", false);
    assert_eq!(key(&mut h, "Tab", false), "C5");
    assert_eq!(shown(&mut h, "B5"), "W");
    key(&mut h, "Tab", false);
    // B6 holds a note: it moves down for the new row.
    assert_eq!(key(&mut h, "Tab", false), "B6");
    assert_eq!(shown(&mut h, "B7"), "note");
    assert_eq!(state(&mut h)["range"], "B2:D6");
    assert_eq!(key(&mut h, "Enter", false), "B7");
    // Outside a table, and Shift+Tab in its first cell, Tab is one cell.
    view(&mut h).apply_selection_ref("G9").expect("G9");
    assert_eq!(key(&mut h, "Tab", false), "H9");
    view(&mut h).apply_selection_ref("B2").expect("B2");
    assert_eq!(key(&mut h, "Tab", true), "A2");
}

#[test]
fn catches_table_design_commands_that_miss_the_table() {
    // Catches: a Table Design check that sets instead of toggling, acts on another table, or does nothing.
    let mut h = sheet();
    let press = |h: &mut Handle, id: &str| {
        h.shell_action("cmd", id).expect(id);
    };
    assert_eq!(state(&mut h)["bandedRows"], true);
    press(&mut h, "table.banded-rows");
    assert_eq!(state(&mut h)["bandedRows"], false);
    press(&mut h, "table.banded-rows=off");
    assert_eq!(state(&mut h)["bandedRows"], false);
    press(&mut h, "table.total-row");
    assert_eq!(state(&mut h)["range"], "B2:D5");
    assert_eq!(shown(&mut h, "D5"), "30");
    press(&mut h, "table.name=Parts");
    assert_eq!(state(&mut h)["name"], "Parts");
    press(&mut h, "table.total-row");
    press(&mut h, "table.resize=B2:C4");
    assert_eq!(state(&mut h)["range"], "B2:C4");
    press(&mut h, "table.header-row");
    let off = state(&mut h);
    assert_eq!(
        (&off["range"], &off["headerRow"]),
        (&"B3:C4".into(), &false.into())
    );
    press(&mut h, "edit.undo");
    press(&mut h, "table.filter-button");
    assert_eq!(state(&mut h)["filterButton"], false);
    press(&mut h, "edit.undo");
    press(&mut h, "edit.undo");
    press(&mut h, "edit.undo");
    assert_eq!(state(&mut h)["range"], "B2:D5");
    assert_eq!(state(&mut h)["totalsRow"], true);
}

/// What the cell editor holds, with the selected part in brackets.
fn typed(h: &mut Handle) -> String {
    let edit = view(h).edit.as_ref().expect("edit");
    let cell = edit.cell();
    let (a, b) = (
        cell.focus().min(cell.anchor()),
        cell.focus().max(cell.anchor()),
    );
    let text = cell.text();
    if a == b {
        text.to_owned()
    } else {
        format!("{}[{}]{}", &text[..a], &text[a..b], &text[b..])
    }
}

#[test]
fn catches_autocomplete_that_guesses_or_cannot_be_refused() {
    // Catches: a column's earlier entries not offered while typing one of them, one offered when two fit, an offer that
    // Backspace or the next letter cannot take away, and one for a number or in a formula.
    let mut h = sheet();
    for (row, text) in [(9, "Bolt"), (10, "Bracket"), (11, "Nut M8"), (12, "2024")] {
        let last = view(&mut h).workbook.sheets.len() - 1;
        h.apply_edit(&format!(
            r#"{{"command":"setCellInput","sheet":{last},"row":{row},"col":6,"text":"{text}"}}"#
        ))
        .expect("edit");
    }
    let type_keys = |h: &mut Handle, keys: &str| {
        for k in keys.chars() {
            h.editor_key(&k.to_string(), false, false, false, false, false)
                .expect("key");
        }
    };
    view(&mut h).apply_selection_ref("G14").expect("G14");
    type_keys(&mut h, "b");
    assert_eq!(typed(&mut h), "b", "Bolt and Bracket both fit");
    type_keys(&mut h, "o");
    assert_eq!(typed(&mut h), "bo[lt]");
    assert_eq!(key(&mut h, "Enter", false), "G15");
    assert_eq!(shown(&mut h, "G14"), "Bolt", "as the column spells it");
    type_keys(&mut h, "nu");
    assert_eq!(typed(&mut h), "nu[t M8]");
    key(&mut h, "Backspace", false);
    assert_eq!(typed(&mut h), "nu");
    key(&mut h, "Enter", false);
    assert_eq!(shown(&mut h, "G15"), "nu", "refused with Backspace");
    type_keys(&mut h, "bolts");
    assert_eq!(typed(&mut h), "bolts");
    key(&mut h, "Escape", false);
    type_keys(&mut h, "20");
    assert_eq!(typed(&mut h), "20", "a number is never completed");
    key(&mut h, "Escape", false);
    type_keys(&mut h, "=nu");
    assert_eq!(typed(&mut h), "=nu");
    key(&mut h, "Escape", false);
    // A blank cell ends the column's block, and F2 edits what is there without offers.
    view(&mut h).apply_selection_ref("G20").expect("G20");
    type_keys(&mut h, "bo");
    assert_eq!(typed(&mut h), "bo");
}

#[test]
fn a_table_formula_is_shown_and_edited_in_the_short_form() {
    // Catches: the formula bar and F2 spelling out `Table1[[#This Row],...]`, and a formula changed by F2 then Enter.
    let mut h = sheet();
    let at = view(&mut h).active;
    let name = {
        let edit = view(&mut h).edit.as_ref().expect("edit");
        edit.host().sheets[at].tables[0].display_name.clone()
    };
    let head = shown(&mut h, "B2");
    let long = format!("{name}[[#This Row],[{head}]]&\"!\"");
    let spec = serde_json::json!({ "command": "setCellInput", "sheet": at, "row": 2, "col": 3, "text": format!("={long}") });
    h.apply_edit(&spec.to_string()).expect("edit");
    view(&mut h).apply_selection_ref("D3").expect("D3");
    let bar = |h: &mut Handle| {
        let x = view(h);
        let target = nitro_xml_xlsx::editor::SelectionTarget::cell(at as u32, 2, 3);
        x.edit
            .as_ref()
            .expect("edit")
            .formula_bar(&target, false)
            .text
    };
    let short = format!("=[@{head}]&\"!\"");
    assert_eq!(bar(&mut h), short);
    key(&mut h, "F2", false);
    assert_eq!(bar(&mut h), short);
    key(&mut h, "Enter", false);
    let edit = view(&mut h).edit.as_ref().expect("edit");
    assert_eq!(edit.input_text(at as u32, 2, 3), format!("={long}"));
}
