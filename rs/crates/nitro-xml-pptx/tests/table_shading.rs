// SPDX-License-Identifier: MIT
//! Table Design's Shading and Borders (#1427): what each does to the model, to the saved `a:tcPr`, and to undo.
use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::table::{CellEdge, CellFill, TableModel};
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::save_pptx;
use serde_json::{json, Value};

/// A 2 x 2 table.
const PLAIN: &[u8] = include_bytes!("../../../../fixtures/agent-generated/pptxgenjs.pptx");

fn open(deck: &[u8]) -> (PptxEditor, String) {
    let mut ed = PptxEditor::open(deck).expect("open");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("the deck has a table")
        .id
        .clone();
    ed.select_elements([id.clone()]);
    (ed, id)
}

fn table(ed: &PptxEditor, id: &str) -> TableModel {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.id == id)
        .and_then(|e| e.table.clone())
        .expect("table")
}

fn slide_xml(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("text")
        .expect("slide part")
        .to_owned()
}

/// Each `a:tc` of the saved slide, in reading order.
fn cells_xml(xml: &str) -> Vec<String> {
    xml.split("<a:tc>")
        .skip(1)
        .filter_map(|rest| rest.split("</a:tc>").next().map(str::to_owned))
        .collect()
}

fn cell(r: u32, c: u32) -> Value {
    json!({ "cellRow": r, "cellCol": c })
}

fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().expect("object") {
        base[k] = v.clone();
    }
    base
}

fn refused(r: Result<(), EditError>) {
    assert!(
        matches!(
            r,
            Err(EditError::Refused { .. } | EditError::Rollback { .. } | EditError::Other { .. })
        ),
        "expected a refusal, got {r:?}"
    );
}

#[test]
fn catches_shading_not_saved_into_the_cell_or_lost_on_reopen() {
    // Catches: Shading changing the model but not writing `a:solidFill` into the cell's `a:tcPr` (PowerPoint shows the
    // table style's colour); the fill landing in another cell or every cell; a theme pick flattened to RGB so it stops
    // following the theme; the fill dropped when the saved deck is opened and edited again; undo leaving it behind.
    let (mut ed, id) = open(PLAIN);
    ed.dispatch_command(
        "tabledesign.shading",
        &with(cell(0, 1), json!({ "color": "#c00000" })),
    )
    .expect("shade");
    assert_eq!(
        table(&ed, &id).rows[0].cells[1].fill,
        Some(CellFill::Solid {
            color: "C00000".into()
        })
    );
    assert_eq!(
        table(&ed, &id).rows[0].cells[0].fill,
        None,
        "the other cells were shaded too"
    );
    ed.dispatch_command(
        "tabledesign.shading",
        &with(
            cell(1, 0),
            json!({ "scheme": "accent2", "lumMod": 60000, "lumOff": 40000 }),
        ),
    )
    .expect("shade with a theme colour");
    let saved = save_pptx(&ed.session.host, PLAIN).expect("save");
    let xml = slide_xml(&saved);
    let tcs = cells_xml(&xml);
    assert!(tcs.len() >= 4, "found {} cells", tcs.len());
    assert!(
        xml.contains(r#"<a:solidFill><a:srgbClr val="C00000"/></a:solidFill>"#),
        "the RGB shading was not saved: {xml}"
    );
    assert!(
        xml.contains(r#"<a:schemeClr val="accent2"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>"#),
        "the theme shading was not saved as a theme colour: {xml}"
    );
    assert_eq!(
        xml.matches("C00000").count(),
        1,
        "the fill landed in more than one cell"
    );

    // Opened again and edited elsewhere, the fill stays.
    let (mut again, _) = open(&saved);
    again
        .dispatch_command("tablelayout.anchor-middle", &cell(1, 1))
        .expect("align");
    let resaved = slide_xml(&save_pptx(&again.session.host, &saved).expect("save again"));
    assert!(
        resaved.contains(r#"<a:srgbClr val="C00000"/>"#),
        "the fill was lost: {resaved}"
    );

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    let undone = slide_xml(&save_pptx(&ed.session.host, PLAIN).expect("save"));
    assert!(
        !undone.contains("C00000") && !undone.contains("accent2\"><a:lumMod"),
        "undo kept the shading"
    );
}

#[test]
fn catches_no_fill_and_bad_colours() {
    // Catches: No Fill writing nothing (the style's band colour shows through) or a bare `a:solidFill`; a pick with no
    // colour, or a colour that is not six hex digits, shading the cell with a made-up default.
    let (mut ed, id) = open(PLAIN);
    ed.dispatch_command(
        "tabledesign.shading",
        &with(cell(0, 0), json!({ "none": true })),
    )
    .expect("no fill");
    assert_eq!(table(&ed, &id).rows[0].cells[0].fill, Some(CellFill::None));
    let xml = slide_xml(&save_pptx(&ed.session.host, PLAIN).expect("save"));
    let first = &cells_xml(&xml)[0];
    assert!(
        first.contains("<a:noFill/></a:tcPr>"),
        "No Fill not saved: {first}"
    );
    refused(ed.dispatch_command("tabledesign.shading", &cell(0, 0)));
    refused(ed.dispatch_command(
        "tabledesign.shading",
        &with(cell(0, 0), json!({ "color": "red" })),
    ));
    refused(ed.dispatch_command(
        "tabledesign.shading",
        &with(cell(7, 0), json!({ "color": "FF0000" })),
    ));
}

#[test]
fn catches_borders_set_on_the_wrong_edges_or_out_of_schema_order() {
    // Catches: All Borders missing an edge, or not writing the neighbour's shared edge (PowerPoint draws the line from
    // either cell, so the two must agree); Outside Borders drawing the inside lines; Inside Borders drawing the outside;
    // the pen's weight lost (1 pt is 12,700 EMU) or its colour ignored; `a:lnL`..`a:lnB` written after the fill, which
    // PowerPoint repairs; No Border leaving the old lines.
    let (mut ed, id) = open(PLAIN);
    ed.dispatch_command(
        "tabledesign.shading",
        &with(cell(0, 0), json!({ "color": "FFFF00" })),
    )
    .expect("shade");
    ed.dispatch_command(
        "tabledesign.borders",
        &json!({ "which": "outside", "color": "FF0000", "weight": 2.25 }),
    )
    .expect("outside borders");
    let red = CellEdge {
        color: Some("FF0000".into()),
        width: 28_575,
    };
    let t = table(&ed, &id);
    // Edges are stored left, right, top, bottom.
    assert_eq!(
        t.rows[0].cells[0].edges[0],
        Some(red.clone()),
        "left of the top-left cell"
    );
    assert_eq!(
        t.rows[0].cells[0].edges[2],
        Some(red.clone()),
        "top of the top-left cell"
    );
    assert_eq!(
        t.rows[0].cells[0].edges[1], None,
        "Outside drew an inside edge"
    );
    assert_eq!(
        t.rows[1].cells[1].edges[3],
        Some(red.clone()),
        "bottom of the bottom-right cell"
    );

    ed.dispatch_command("tabledesign.borders", &json!({ "value": "inside" }))
        .expect("inside borders");
    let black = CellEdge {
        color: Some("000000".into()),
        width: 12_700,
    };
    let t = table(&ed, &id);
    assert_eq!(
        t.rows[0].cells[0].edges[1],
        Some(black.clone()),
        "right of the top-left cell"
    );
    assert_eq!(
        t.rows[0].cells[1].edges[0],
        Some(black.clone()),
        "the neighbour's shared edge"
    );
    assert_eq!(
        t.rows[0].cells[0].edges[0],
        Some(red),
        "Inside changed an outside edge"
    );

    let xml = slide_xml(&save_pptx(&ed.session.host, PLAIN).expect("save"));
    let first = &cells_xml(&xml)[0];
    let order: Vec<usize> = [
        "<a:lnL",
        "<a:lnR",
        "<a:lnT",
        "<a:lnB",
        "<a:solidFill><a:srgbClr val=\"FFFF00\"",
    ]
    .iter()
    .map(|k| {
        first
            .find(k)
            .unwrap_or_else(|| panic!("{k} missing from {first}"))
    })
    .collect();
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "tcPr children out of schema order: {first}"
    );
    assert!(
        first.contains(r#"<a:lnL w="28575""#),
        "the weight was not saved: {first}"
    );
    assert_eq!(
        first.matches("<a:lnL").count(),
        1,
        "the cell's own edge was kept beside the new one: {first}"
    );

    ed.dispatch_command(
        "tabledesign.borders",
        &with(cell(0, 0), json!({ "which": "none" })),
    )
    .expect("no border");
    let xml = slide_xml(&save_pptx(&ed.session.host, PLAIN).expect("save"));
    let first = &cells_xml(&xml)[0];
    // The fixture's own edges are `w="0"` no-lines, so the 1 pt no-line shows No Border was written, not kept.
    assert!(
        first.contains(r#"<a:lnL w="12700" cap="flat" cmpd="sng" algn="ctr"><a:noFill/></a:lnL>"#),
        "No Border left a line: {first}"
    );
    let pr = first.split("<a:tcPr").nth(1).expect("a tcPr");
    assert!(
        !pr.contains("FF0000") && !pr.contains(r#"val="000000""#),
        "No Border left a line: {pr}"
    );
    refused(ed.dispatch_command("tabledesign.borders", &json!({ "which": "diagonal" })));
    refused(ed.dispatch_command(
        "tabledesign.borders",
        &json!({ "which": "all", "none": true }),
    ));
}
