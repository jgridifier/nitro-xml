// SPDX-License-Identifier: MIT
//! #547: replay pane edits over both an unfrozen and an already-frozen workbook.
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::Value;

fn pane(session: &EditorSession) -> (u32, u32) {
    session.host().sheets[0]
        .view
        .freeze
        .as_ref()
        .map(|p| (p.rows, p.cols))
        .unwrap_or((0, 0))
}

#[test]
fn freeze_panes_corpus() {
    // Catches: pane edits fail save/reopen or undo/redo when replacing an existing pane.
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/generated/xlsx/cells_1k.xlsx"
    ))
    .unwrap();
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/freeze-panes.json")).unwrap();
    for existing in [false, true] {
        let mut initial = EditorSession::open(&bytes).unwrap();
        if existing {
            initial
                .dispatch_chrome("view.freeze-panes", &SelectionTarget::cell(0, 3, 2))
                .unwrap();
        }
        let source = initial.save(&bytes).unwrap();
        for case in &cases {
            let mut session = EditorSession::open(&source).unwrap();
            let old = pane(&session);
            let target = SelectionTarget::cell(
                0,
                case["row"].as_u64().unwrap() as u32,
                case["col"].as_u64().unwrap() as u32,
            );
            session
                .dispatch_chrome(case["command"].as_str().unwrap(), &target)
                .unwrap();
            let want = (
                case["rows"].as_u64().unwrap() as u32,
                case["cols"].as_u64().unwrap() as u32,
            );
            assert_eq!(pane(&session), want, "{case}");
            let saved = session.save(&source).unwrap();
            let reopened = EditorSession::open(&saved).unwrap();
            assert_eq!(pane(&reopened), want, "save/reopen {case}");
            let mut zip = nitro_xml_opc::zip::ZipPackage::open(&saved).unwrap();
            let xml =
                String::from_utf8(zip.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap();
            if want == (0, 0) {
                assert!(!xml.contains("<pane "), "{xml}");
            } else {
                assert!(xml.contains("state=\"frozen\""), "{xml}");
                assert!(
                    xml.contains(&format!(
                        "activePane=\"{}\"",
                        case["pane"].as_str().unwrap()
                    )),
                    "{xml}"
                );
                assert!(
                    xml.contains(&format!(
                        "topLeftCell=\"{}\"",
                        case["topLeft"].as_str().unwrap()
                    )),
                    "{xml}"
                );
            }
            session.dispatch_chrome("edit.undo", &target).unwrap();
            assert_eq!(pane(&session), old, "undo {case}");
            let undone = session.save(&source).unwrap();
            assert_eq!(pane(&EditorSession::open(&undone).unwrap()), old);
            session.dispatch_chrome("edit.redo", &target).unwrap();
            assert_eq!(pane(&session), want, "redo {case}");
        }
    }
}
