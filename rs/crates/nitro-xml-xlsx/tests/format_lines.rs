// SPDX-License-Identifier: MIT
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    let mut t = SelectionTarget::cell(0, r.start.row, r.start.col);
    t.range = range.to_owned();
    t
}

/// What a refused command must leave alone: the stored cells, the style table and the history.
type Fingerprint = (Vec<(u32, u32, Option<u32>)>, usize, bool, u64);

fn fingerprint(ed: &EditorSession) -> Fingerprint {
    let host = ed.host();
    let cells = host.sheets[0]
        .cells
        .iter()
        .map(|c| (c.row, c.col, c.style_id))
        .collect();
    (
        cells,
        host.workbook.styles.len(),
        host.is_dirty(),
        ed.history_stamp().to_bits(),
    )
}

#[test]
fn over_cap_format_commands_are_refused_and_edit_nothing() {
    // Catches: a format command over the 4096-cell cap silently restyling only the active cell (or
    // another range) instead of refusing, or a refused command still editing the workbook.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let before = fingerprint(&ed);
    for range in ["A1:Z1000", "A1:A1048576", "A1:XFD1048576"] {
        let t = target(range);
        for id in [
            "home.bold",
            "home.italic",
            "home.format-percent",
            "home.align-center",
            "home.border-all",
            "home.merge-cells",
        ] {
            let err = ed.dispatch_chrome(id, &t).expect_err(id).to_string();
            assert!(
                err.contains(range) && err.contains("4096"),
                "{id} on {range} must name the range and the cap: {err}"
            );
            assert_eq!(fingerprint(&ed), before, "{id} on {range} edited something");
        }
        let raw = ed.apply_raw(
            "applyStyle",
            serde_json::json!({
                "sheet": 0, "range": range, "patch": { "font": { "bold": true } },
            }),
        );
        assert!(raw.is_err(), "raw applyStyle on {range}");
        assert_eq!(fingerprint(&ed), before);
    }
    ed.dispatch_chrome("home.bold", &target("A1:B2"))
        .expect("an in-cap range still formats");
    assert_ne!(fingerprint(&ed), before);
}
