// SPDX-License-Identifier: MIT
//! #547: Freeze Top Row / First Column / Panes freeze from the first visible cell, not the sheet origin.
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{CellAddress, CellRange, SheetSelection};

fn sheet_xml(bytes: &[u8]) -> String {
    let mut zip = nitro_xml_opc::zip::ZipPackage::open(bytes).unwrap();
    String::from_utf8(zip.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap()
}

fn sheet_view(xml: &str) -> &str {
    let at = xml.find("<sheetViews>").unwrap();
    let end = xml.find("</sheetViews>").unwrap();
    &xml[at..end]
}

/// `(rows, cols, origin_row, origin_col)` of the frozen pane, all 0 when there is none.
fn pane(session: &EditorSession) -> (u32, u32, u32, u32) {
    session.host().sheets[0]
        .view
        .freeze
        .as_ref()
        .map_or((0, 0, 0, 0), |p| {
            (p.rows, p.cols, p.origin_row, p.origin_col)
        })
}

/// (command, active cell, first visible cell, split (rows, cols, origin_row, origin_col), exact XML)
type Case = (
    &'static str,
    (u32, u32),
    (u32, u32),
    (u32, u32, u32, u32),
    &'static str,
);

#[test]
fn freeze_uses_the_scroll_position() {
    // Catches: Freeze Top Row / First Column / Panes freezing row 1 / column A (or the active cell's
    // distance from the sheet origin) when the view is scrolled, so the wrong rows are kept on screen.
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/generated/xlsx/cells_1k.xlsx"
    ))
    .unwrap();
    let cases: [Case; 3] = [
        (
            "view.freeze-top-row",
            (19, 0),
            (19, 0),
            (20, 0, 19, 0),
            "<sheetView tabSelected=\"1\" topLeftCell=\"A20\" workbookViewId=\"0\">\
             <pane ySplit=\"1\" topLeftCell=\"A21\" activePane=\"bottomLeft\" state=\"frozen\"/>\
             <selection pane=\"bottomLeft\" activeCell=\"A20\" sqref=\"A20\"/>",
        ),
        (
            "view.freeze-first-column",
            (0, 7),
            (0, 7),
            (0, 8, 0, 7),
            "<sheetView tabSelected=\"1\" topLeftCell=\"H1\" workbookViewId=\"0\">\
             <pane xSplit=\"1\" topLeftCell=\"I1\" activePane=\"topRight\" state=\"frozen\"/>\
             <selection pane=\"topRight\" activeCell=\"H1\" sqref=\"H1\"/>",
        ),
        (
            "view.freeze-panes",
            (29, 4),
            (19, 2),
            (29, 4, 19, 2),
            "<sheetView tabSelected=\"1\" topLeftCell=\"C20\" workbookViewId=\"0\">\
             <pane xSplit=\"2\" ySplit=\"10\" topLeftCell=\"E30\" activePane=\"bottomRight\" state=\"frozen\"/>\
             <selection pane=\"topRight\" activeCell=\"E20\" sqref=\"E20\"/>\
             <selection pane=\"bottomLeft\" activeCell=\"C30\" sqref=\"C30\"/>\
             <selection pane=\"bottomRight\" activeCell=\"E30\" sqref=\"E30\"/>",
        ),
    ];
    for (command, (row, col), (top_row, top_col), want, xml_want) in cases {
        let mut session = EditorSession::open(&bytes).unwrap();
        let active = CellAddress { row, col };
        session.host_mut().sheets[0].view.selection = Some(SheetSelection {
            active,
            anchor: active,
            ranges: vec![CellRange {
                start: active,
                end: active,
            }],
        });
        let before = session.host().sheets[0].view.clone();
        let target = SelectionTarget::cell(0, row, col).with_top_left(top_row, top_col);
        session.dispatch_chrome(command, &target).unwrap();
        assert_eq!(pane(&session), want, "{command}");

        let saved = session.save(&bytes).unwrap();
        let xml = sheet_xml(&saved);
        assert!(
            sheet_view(&xml).contains(xml_want),
            "{command}: {}",
            sheet_view(&xml)
        );
        let reopened = EditorSession::open(&saved).unwrap();
        assert_eq!(pane(&reopened), want, "reopen {command}");
        assert_eq!(
            reopened.host().sheets[0].view.top_left,
            session.host().sheets[0].view.top_left,
            "reopen scroll pane {command}"
        );

        session.dispatch_chrome("edit.undo", &target).unwrap();
        assert_eq!(session.host().sheets[0].view, before, "undo {command}");
        assert!(
            !sheet_xml(&session.save(&bytes).unwrap()).contains("<pane "),
            "undo {command}"
        );
        session.dispatch_chrome("edit.redo", &target).unwrap();
        assert_eq!(pane(&session), want, "redo {command}");
    }
}

#[test]
fn refuses_a_bad_top_left_cell() {
    // Catches: an out-of-range or missing scroll position silently freezing from the sheet origin.
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/generated/xlsx/cells_1k.xlsx"
    ))
    .unwrap();
    let mut session = EditorSession::open(&bytes).unwrap();
    let target = SelectionTarget::cell(0, 0, 0).with_top_left(1_048_576, 0);
    assert!(session
        .dispatch_chrome("view.freeze-top-row", &target)
        .is_err());
    let last_row = SelectionTarget::cell(0, 0, 0).with_top_left(1_048_575, 0);
    assert!(session
        .dispatch_chrome("view.freeze-top-row", &last_row)
        .is_err());
    assert_eq!(pane(&session), (0, 0, 0, 0));
    for args in [
        serde_json::json!({ "sheet": 0, "freezeRows": 1 }),
        serde_json::json!({ "sheet": 0, "freezeRows": 1, "topLeftRow": -1, "topLeftCol": 0 }),
    ] {
        assert!(
            session.apply_raw("setSheetView", args.clone()).is_err(),
            "{args}"
        );
    }
}
