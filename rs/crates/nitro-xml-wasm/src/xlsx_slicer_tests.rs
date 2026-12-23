// SPDX-License-Identifier: MIT
//! Slicers in the page (#1466): what a press leaves on, when the buttons are worked out again, and a viewer's filter.
#![cfg(test)]

use nitro_xml_xlsx::edit::slicers::SLICER_ID;
use serde_json::{json, Value};

use crate::handle::Handle;

const PLAIN: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");

fn open(bytes: &[u8], read_only: bool) -> Handle {
    let mut h = Handle::new(bytes.to_vec());
    h.open_document("orders.xlsx").expect("open");
    if !read_only {
        h.load_editor_chrome();
        h.set_read_only(false);
    }
    let x = h.xlsx.as_mut().expect("xlsx");
    (x.viewport_w, x.viewport_h) = (1200, 800);
    h
}

fn edit(h: &mut Handle, spec: Value) {
    h.apply_edit(&spec.to_string())
        .unwrap_or_else(|e| panic!("{spec}: {e:?}"));
}

/// A table of five orders at A1:B6, and a slicer for each column.
fn orders() -> Handle {
    let mut h = open(PLAIN, false);
    edit(&mut h, json!({ "command": "addSheet", "name": "Orders" }));
    let sheet = h.xlsx.as_ref().unwrap().active;
    let rows = [
        ["Region", "Rep"],
        ["East", "Ann"],
        ["West", "Bob"],
        ["East", "Cal"],
        ["North", "Ann"],
        ["West", "Ann"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            edit(
                &mut h,
                json!({ "command": "setCellInput", "sheet": sheet, "row": r, "col": c, "text": text }),
            );
        }
    }
    edit(
        &mut h,
        json!({ "command": "createTable", "sheet": sheet, "range": "A1:B6", "headers": true }),
    );
    edit(
        &mut h,
        json!({ "command": "insertSlicer", "sheet": sheet, "row": 1, "col": 0, "fields": ["Region", "Rep"] }),
    );
    h
}

fn ask(h: &mut Handle, spec: Value) -> Value {
    let bytes = h.bytes.clone();
    let x = h.xlsx.as_mut().expect("xlsx");
    // The frame before the press worked the buttons out.
    x.ensure_slicers(&bytes);
    x.slicer_op(&bytes, &spec.to_string())
        .unwrap_or_else(|e| panic!("{spec}: {e}"))
}

/// A press as the page makes it: the answer is applied as one edit.
fn press(h: &mut Handle, spec: Value) {
    let r = ask(h, spec.clone());
    if r["same"] == false {
        edit(
            h,
            json!({ "command": "setSlicerItems", "name": spec["name"], "items": r["items"] }),
        );
    }
    ask(h, json!({ "do": "select", "name": spec["name"] }));
}

fn on(h: &Handle, name: &str) -> String {
    let all = &h.xlsx.as_ref().unwrap().slicers.buttons[name].values;
    let on = all.iter().filter(|v| v.selected).map(|v| v.text.as_str());
    on.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_press_picks_adds_and_takes_a_run_of_buttons() {
    // Catches: a second press that adds instead of replacing, Ctrl that replaces, Shift that forgets the first button,
    // a last button that can be let go (every row hidden), and buttons that stay as they were after an edit or an undo.
    let mut h = orders();
    let region = |what: Value| {
        let mut spec = json!({ "do": "press", "name": "Region" });
        for (k, v) in what.as_object().unwrap() {
            spec[k] = v.clone();
        }
        spec
    };
    press(&mut h, region(json!({ "at": 0 })));
    assert_eq!(on(&h, "Region"), "East");
    press(&mut h, region(json!({ "at": 2, "add": true })));
    assert_eq!(on(&h, "Region"), "East West");
    press(&mut h, region(json!({ "at": 1 })));
    assert_eq!(on(&h, "Region"), "North");
    assert!(ask(&mut h, region(json!({ "at": 1 })))["same"] == true);
    press(&mut h, region(json!({ "at": 2, "from": 1 })));
    assert_eq!(on(&h, "Region"), "North West");
    ask(&mut h, json!({ "do": "multi", "name": "Region" }));
    press(&mut h, region(json!({ "at": 1 })));
    assert_eq!(on(&h, "Region"), "West");
    press(&mut h, region(json!({ "at": 2 })));
    assert_eq!(on(&h, "Region"), "East North West", "none is no filter");
    h.shell_action("cmd", "edit.undo").expect("undo");
    ask(&mut h, json!({ "do": "select", "name": "Region" }));
    assert_eq!(on(&h, "Region"), "West");
    press(&mut h, json!({ "do": "clear", "name": "Region" }));

    // A cell typed in the table is a new button; one typed beside it leaves them be.
    let sheet = h.xlsx.as_ref().unwrap().active;
    edit(
        &mut h,
        json!({ "command": "setCellInput", "sheet": sheet, "row": 20, "col": 9, "text": "x" }),
    );
    assert_eq!(h.xlsx.as_ref().unwrap().slicers_for, Some(sheet));
    edit(
        &mut h,
        json!({ "command": "setCellInput", "sheet": sheet, "row": 2, "col": 0, "text": "South" }),
    );
    ask(&mut h, json!({ "do": "select", "name": "Region" }));
    assert_eq!(on(&h, "Region"), "East North South West");
}

#[test]
fn a_slicer_is_picked_dragged_and_deleted_like_a_chart() {
    // Catches: a press on a slicer's caption that selects the cell behind it, a tab that never opens, a drag that Undo
    // leaves where it was let go, and Delete clearing cells instead.
    let mut h = orders();
    let state = |h: &Handle| -> Value {
        let text = h.xlsx.as_ref().unwrap().slicer_state();
        serde_json::from_str(&text).unwrap_or(Value::Null)
    };
    assert_eq!(state(&h)["name"], "Rep", "the new one is selected");
    let at = |h: &Handle| {
        let edit = h.xlsx.as_ref().unwrap().edit.as_ref().unwrap();
        edit.host().any_chart_box(SLICER_ID)
    };
    let was = at(&h).expect("box");
    let mouse = |h: &mut Handle, kind: u8, x: i64, y: i64| {
        let x_state = h.xlsx.as_mut().unwrap();
        x_state.on_pointer(kind, 0, x as f32, y as f32, 0);
    };
    let (x, y) = (was.0 + 120, was.1 + 40);
    ask(&mut h, json!({ "do": "select", "name": "Rep" }));
    mouse(&mut h, 0, x, y);
    assert_eq!(state(&h)["name"], "Region");
    mouse(&mut h, 1, x + 30, y + 40);
    mouse(&mut h, 2, x + 30, y + 40);
    assert_eq!(at(&h), Some((was.0 + 30, was.1 + 40, was.2, was.3)));
    h.shell_action("cmd", "edit.undo").expect("undo");
    assert_eq!(at(&h), Some(was));
    mouse(&mut h, 0, x, y);
    mouse(&mut h, 2, x, y);
    h.shell_action("cmd", "chart.delete").expect("delete");
    assert_eq!(at(&h), None);
    assert_eq!(state(&h), Value::Null);
}

#[test]
fn a_viewer_shows_and_uses_slicers_without_an_edit() {
    // Catches: a slicer that says "not shown", or is empty, in a file that is only viewed, and a press there that opens
    // an edit session.
    let mut h = orders();
    let bytes = h.save_document().expect("save");
    let mut v = open(&bytes, true);
    let r = ask(&mut v, json!({ "do": "press", "name": "Rep", "at": 1 }));
    assert_eq!(r["items"], json!(["Bob"]));
    let mut spec = json!({ "command": "applyTableFilter", "values": ["Bob"], "blank": false });
    for k in ["sheet", "table", "colId"] {
        spec[k] = r["table"][k].clone();
    }
    v.shell_action("view-filter", &spec.to_string())
        .expect("filter");
    ask(&mut v, json!({ "do": "select", "name": "Rep" }));
    assert_eq!(on(&v, "Rep"), "Bob");
    let list = ask(&mut v, json!({ "do": "list" }));
    assert_eq!(list["slicers"][1]["items"][1]["selected"], true, "{list}");
    assert!(v.xlsx.as_ref().unwrap().edit.is_none());
}

#[test]
fn the_last_slicer_leaves_the_grid_when_it_is_deleted_and_when_its_insert_is_undone() {
    // Catches: the only slicer of a workbook staying on the sheet, with nothing behind it, after Delete.
    let mut h = orders();
    // As a frame does: the slicers of the sheet whose buttons it can paint.
    let drawn = |h: &mut Handle| {
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().expect("xlsx");
        x.ensure_slicers(&bytes);
        let sheet = &x.edit.as_ref().expect("edit").host().sheets[x.active];
        assert_eq!(sheet.drawings.len(), x.slicers.buttons.len());
        sheet.drawings.len()
    };
    assert_eq!(drawn(&mut h), 2);
    edit(&mut h, json!({ "command": "deleteSlicer", "name": "Rep" }));
    edit(
        &mut h,
        json!({ "command": "deleteSlicer", "name": "Region" }),
    );
    assert_eq!(drawn(&mut h), 0);
    for want in [1, 2, 0, 0] {
        h.shell_action("cmd", "edit.undo").expect("undo");
        assert_eq!(drawn(&mut h), want);
    }
}
