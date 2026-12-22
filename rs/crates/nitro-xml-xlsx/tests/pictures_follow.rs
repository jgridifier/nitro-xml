// SPDX-License-Identifier: MIT
//! Pictures and shapes that came with a file move with the rows and columns under them (#1466).
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{DrawingAnchor, DrawingObject};
use serde_json::json;

const FEATURES: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");
const SAMPLES: &[u8] =
    include_bytes!("../../../../fixtures/real/xlsx/poi-ConditionalFormattingSamples.xlsx");

/// The sheet with the most pictures and shapes, and where they are.
fn boxes(s: &EditorSession) -> (usize, Vec<DrawingAnchor>) {
    let on = |i: usize| {
        let all = s.host().sheets[i].drawings.iter();
        all.filter(|d| {
            matches!(
                d,
                DrawingObject::Image { .. } | DrawingObject::Unsupported { .. }
            )
        })
        .map(|d| d.anchor().clone())
        .collect::<Vec<_>>()
    };
    let sheets = 0..s.host().sheets.len();
    let best = sheets.max_by_key(|i| on(*i).len()).expect("a sheet");
    (best, on(best))
}

// Catches: a logo or a text box left behind when rows are inserted above it, on the sheet or in the saved file, one that
// undo leaves in the new place, and one above the inserted rows that moves.
#[test]
fn pictures_and_shapes_follow_inserted_rows_and_columns() {
    for bytes in [FEATURES, SAMPLES] {
        let mut s = EditorSession::open(bytes).expect("open");
        let (sheet, was) = boxes(&s);
        assert!(!was.is_empty());
        let at = was.iter().map(|a| a.from.row).max().expect("one");
        s.apply_raw(
            "insertRows",
            json!({ "sheet": sheet, "at": at, "count": 3 }),
        )
        .expect("rows");
        s.apply_raw(
            "insertColumns",
            json!({ "sheet": sheet, "at": 0, "count": 2 }),
        )
        .expect("columns");
        let (_, now) = boxes(&s);
        for (a, b) in was.iter().zip(&now) {
            let down = if a.from.row >= at { 3 } else { 0 };
            assert_eq!(b.from.row, a.from.row + down);
            assert_eq!(b.from.col, a.from.col + 2);
            assert_eq!(b.from.row_offset, a.from.row_offset);
        }
        let saved = EditorSession::open(&s.save(bytes).expect("save")).expect("reopen");
        assert_eq!(boxes(&saved).1, now);
        for _ in 0..2 {
            s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
                .expect("undo");
        }
        assert_eq!(boxes(&s).1, was);
    }
}
