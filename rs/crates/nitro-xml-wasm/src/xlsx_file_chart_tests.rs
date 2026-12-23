// SPDX-License-Identifier: MIT
//! A chart that came with the file answers the mouse and the ribbon like one made here (#1466).
#![cfg(test)]

use nitro_xml_xlsx::edit::file_charts::FILE_CHART_ID;

use crate::handle::Handle;

const CITIES: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-DataTableCities.xlsx");

fn open(read_only: bool) -> Handle {
    let mut h = Handle::new(CITIES.to_vec());
    h.open_document("cities.xlsx").expect("open");
    if !read_only {
        h.load_editor_chrome();
        h.set_read_only(false);
        // The first edit starts the session.
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"x"}"#)
            .expect("edit");
    }
    let x = h.xlsx.as_mut().expect("xlsx");
    (x.viewport_w, x.viewport_h) = (1200, 800);
    h
}

fn at(h: &Handle) -> (i64, i64, i64, i64) {
    let edit = h.xlsx.as_ref().unwrap().edit.as_ref().expect("session");
    edit.host().any_chart_box(FILE_CHART_ID).expect("chart")
}

fn mouse(h: &mut Handle, kind: u8, x: i64, y: i64) {
    let state = h.xlsx.as_mut().unwrap();
    state.on_pointer(kind, 0, x as f32, y as f32, 0);
}

#[test]
fn a_chart_of_the_file_is_picked_dragged_restyled_and_deleted() {
    // Catches: a press on a chart of the file that selects the cell behind it, a drag that Undo leaves where it was let go,
    // a Chart Design tab that never opens for it, and Delete clearing cells instead.
    let mut h = open(false);
    let was = at(&h);
    // Row and column headings stand before the grid.
    let (x, y) = (was.0 + 120, was.1 + 90);
    mouse(&mut h, 0, x, y);
    let chart = |h: &Handle| h.xlsx.as_ref().unwrap().selected_chart_json();
    let told = chart(&h).expect("selected");
    assert_eq!(told["kind"], "scatter");
    let bytes = h.bytes.clone();
    let content = h.xlsx.as_mut().unwrap().host_content(&bytes).expect("read");
    assert_eq!(
        content["sheets"][0]["charts"][0], told,
        "an agent can name it"
    );
    assert_eq!(content["sheets"][2]["charts"], serde_json::json!([]));
    mouse(&mut h, 1, x + 50, y + 30);
    mouse(&mut h, 2, x + 50, y + 30);
    assert_eq!(at(&h), (was.0 + 50, was.1 + 30, was.2, was.3));
    h.shell_action("cmd", "edit.undo").expect("undo");
    assert_eq!(at(&h), was);

    // A drag given up with a refusal or Escape leaves no trace either.
    mouse(&mut h, 0, x, y);
    mouse(&mut h, 1, x + 70, y);
    h.xlsx.as_mut().unwrap().chart_cancel();
    assert_eq!(at(&h), was);

    mouse(&mut h, 0, x, y);
    mouse(&mut h, 2, x, y);
    h.shell_action("cmd", "chart.legend=top").expect("legend");
    assert_eq!(chart(&h).expect("still selected")["legend"], "top");
    h.shell_action("cmd", "chart.delete").expect("delete");
    assert!(chart(&h).is_none());
    h.shell_action("cmd", "edit.undo").expect("undo");
    assert_eq!(at(&h), was);
}

#[test]
fn a_viewer_leaves_the_chart_alone() {
    // Catches: grips and a move in a viewer that can't save them.
    let mut h = open(true);
    mouse(&mut h, 0, 300, 400);
    assert!(h.xlsx.as_ref().unwrap().selected_chart.is_none());
}

#[test]
fn a_move_undone_leaves_the_drawing_as_it_was_in_the_file() {
    // Catches: a chart that was moved, retitled and deleted, then brought back by Undo, and is saved somewhere else.
    let drawing = |bytes: &[u8]| {
        let mut p = nitro_xml::opc::opc::Package::open(bytes).expect("package");
        (p.text("xl/drawings/drawing1.xml")
            .expect("read")
            .expect("text"))
        .to_owned()
    };
    let mut h = open(false);
    let was = at(&h);
    let (x, y) = (was.0 + 120, was.1 + 90);
    mouse(&mut h, 0, x, y);
    mouse(&mut h, 1, x + 60, y + 25);
    mouse(&mut h, 2, x + 60, y + 25);
    assert_ne!(drawing(&h.save_document().expect("save")), drawing(CITIES));
    let look = format!(r#"{{"command":"setChartTitle","id":{FILE_CHART_ID},"title":"T"}}"#);
    h.apply_edit(&look).expect("title");
    h.shell_action("cmd", "chart.delete").expect("delete");
    for _ in 0..3 {
        h.shell_action("cmd", "edit.undo").expect("undo");
    }
    assert_eq!(drawing(&h.save_document().expect("save")), drawing(CITIES));
}
