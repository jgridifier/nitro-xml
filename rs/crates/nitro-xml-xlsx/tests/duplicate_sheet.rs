// SPDX-License-Identifier: MIT
//! Duplicate Sheet on sheets with tables, charts, pictures and names of their own: the copy works on its own cells, on
//! screen and in the saved file.
use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{resolve_part_path, Package, RelMode};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{DrawingObject, DumpCellValue};
use serde_json::{json, Value};

const COMPS: &[u8] = include_bytes!("../../../../fixtures/product-test/xlsx/comps.xlsx");
/// A chart, a picture and a table on one sheet, written by Excel.
const FEATURES: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");
const SMARTART: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/9ed0ab63f8de_excel-smartart.xlsx");

fn run(s: &mut EditorSession, id: &str, args: Value) {
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn step(s: &mut EditorSession, back: bool) {
    let id = if back { "edit.undo" } else { "edit.redo" };
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect(id);
}

fn text(bytes: &[u8], name: &str) -> String {
    let mut p = Package::open(bytes).expect("package");
    p.text(name).expect("read").expect(name).to_owned()
}

/// Its part, its text and its box.
type Chart = (String, String, (i64, i64, i64, i64));

/// Every chart on the sheet.
fn charts(s: &EditorSession, sheet: usize) -> Vec<Chart> {
    let host = s.host();
    host.sheets[sheet]
        .drawings
        .iter()
        .filter_map(|d| match d {
            DrawingObject::Chart {
                part_name,
                chart_xml,
                ..
            } => {
                let at = host.any_chart_box(host.chart_id_of(part_name)?)?;
                Some((part_name.clone(), chart_xml.clone(), at))
            }
            _ => None,
        })
        .collect()
}

/// The formulas in a chart's text.
fn formulas(xml: &str) -> Vec<&str> {
    xml.split("<c:f>")
        .skip(1)
        .filter_map(|t| t.split("</c:f>").next())
        .collect()
}

/// What each drawing of a sheet is and where it is; a chart also with the name of its box.
fn shown(s: &EditorSession, sheet: usize) -> Vec<String> {
    s.host().sheets[sheet]
        .drawings
        .iter()
        .map(|d| {
            let what = match d {
                DrawingObject::Chart { name, .. } => format!("chart {name:?}"),
                DrawingObject::Image {
                    part_name,
                    name,
                    data_url,
                    ..
                } => format!("picture {part_name} {name:?} {}", data_url.is_some()),
                DrawingObject::Unsupported { description, .. } => description.clone(),
                DrawingObject::Slicer(s) => format!("slicer {}", s.caption),
            };
            format!("{what} {:?}", d.anchor())
        })
        .collect()
}

/// Every relationship goes to a part that is there, every part a chart or a drawing has is its own, and all of it is
/// well-formed: what Excel checks before it calls a file damaged.
fn sound(bytes: &[u8]) {
    let mut p = Package::open(bytes).expect("package");
    let names: Vec<String> = p.part_names().map(str::to_owned).collect();
    let mut owners: HashMap<String, String> = HashMap::new();
    for name in names.iter().filter(|n| !n.ends_with(".rels")) {
        if name.ends_with(".xml") {
            let xml = p.text(name).expect("read").expect("text").to_owned();
            nitro_xml_opc::xml::parse_xml_str(&xml).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let rels: Vec<_> = p.rels(name).expect("rels").values().cloned().collect();
        let mut ids = HashSet::new();
        for r in rels {
            assert!(ids.insert(r.id.clone()), "{name} has {} twice", r.id);
            if r.mode == RelMode::External || r.target.starts_with('#') {
                continue;
            }
            let to = resolve_part_path(name, &r.target);
            assert!(p.has(&to), "{name} names {to}, which is not there");
            assert!(p.content_type(&to).is_some(), "{to} has no content type");
            if [
                "/drawing",
                "/chart",
                "/chartStyle",
                "/table",
                "/diagramData",
            ]
            .iter()
            .any(|t| r.type_.ends_with(t))
            {
                if let Some(other) = owners.insert(to.clone(), name.clone()) {
                    panic!("{to} belongs to both {other} and {name}");
                }
            }
        }
    }
}

#[test]
fn formulas_of_the_copy_name_its_own_table() {
    // Catches: the copy's formulas still naming the source's table, where `[#This Row]` has no row for them: every
    // calculated column of the copy showed #VALUE!.
    let mut s = EditorSession::open(COMPS).expect("open");
    let at = s
        .host()
        .sheets
        .iter()
        .position(|w| !w.tables.is_empty())
        .expect("a sheet with a table");
    let old = s.host().sheets[at].tables[0].display_name.clone();
    let mine: Vec<_> = s.host().sheets[at].cells.clone();
    assert!(mine
        .iter()
        .any(|c| c.formula.as_deref().is_some_and(|f| f.contains(&old))));
    run(&mut s, "duplicateSheet", json!({ "index": at }));
    let new = s.host().sheets[at + 1].tables[0].display_name.clone();
    assert_ne!(new, old);
    // Prices typed on both sheets: C5 is the first, E5 the market cap it goes into.
    for (sheet, price) in [(at, "10"), (at + 1, "20")] {
        run(
            &mut s,
            "setCellInput",
            json!({ "sheet": sheet, "row": 4, "col": 2, "text": price }),
        );
    }
    let check = |s: &EditorSession| {
        let cell = |sheet: usize, row: u32, col: u32| {
            let sheet = &s.host().sheets[sheet];
            let at = sheet.find_cell_pos(row, col).expect("cell");
            sheet.cells[at].clone()
        };
        let cap = |sheet: usize| match cell(sheet, 4, 4).value {
            DumpCellValue::Number(n) => n,
            other => panic!("no market cap: {other:?}"),
        };
        assert!((cap(at) - 706.0).abs() < 1e-6);
        assert!((cap(at + 1) - 1412.0).abs() < 1e-6);
        for was in mine.iter().filter(|c| c.formula.is_some()) {
            assert_eq!(cell(at, was.row, was.col).formula, was.formula);
            let there = cell(at + 1, was.row, was.col).formula.expect("formula");
            assert!(!there.contains(&format!("{old}[")), "{there}");
        }
    };
    check(&s);
    let bytes = s.save(COMPS).expect("save");
    sound(&bytes);
    check(&EditorSession::open(&bytes).expect("reopen"));
    step(&mut s, true);
    step(&mut s, true);
    step(&mut s, true);
    assert_eq!(s.host().sheets[at].cells.len(), mine.len());
    step(&mut s, false);
    assert_eq!(s.host().sheets[at + 1].tables[0].display_name, new);
}

#[test]
fn a_chart_and_a_picture_come_along_and_are_the_copys_own() {
    // Catches: charts and pictures missing from the saved copy, a copied chart that still shows the source's cells, and
    // one that shares its part, so moving or deleting it changed the chart on the source.
    let mut s = EditorSession::open(FEATURES).expect("open");
    let at = (0..s.host().sheets.len())
        .find(|i| !charts(&s, *i).is_empty())
        .expect("a sheet with a chart");
    let (was, all) = (charts(&s, at), shown(&s, at));
    let source = s.host().sheets[at].name.clone();
    assert!(all.iter().any(|d| d.starts_with("picture")), "{all:?}");
    assert!(formulas(&was[0].1).iter().any(|f| f.contains(&source)));
    run(&mut s, "duplicateSheet", json!({ "index": at }));
    let copy = at + 1;
    let named = nitro_xml_xlsx::edit::sheet_refs::quote_sheet(&s.host().sheets[copy].name);
    assert_eq!(shown(&s, copy), all);
    let there = charts(&s, copy);
    assert_ne!(there[0].0, was[0].0);
    for f in formulas(&there[0].1) {
        assert!(f.starts_with(&format!("{named}!")), "{f}");
    }

    let bytes = s.save(FEATURES).expect("save");
    sound(&bytes);
    let again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!((shown(&again, at), shown(&again, copy)), (all.clone(), all));
    assert_eq!(charts(&again, at), was);
    assert_eq!(formulas(&charts(&again, copy)[0].1), formulas(&there[0].1));

    // The copy's chart is moved, and then deleted: the source's stays.
    let id = s.host().chart_id_of(&there[0].0).expect("id");
    run(
        &mut s,
        "setChartBox",
        json!({ "id": id, "x": 40, "y": 60, "w": 300, "h": 200 }),
    );
    assert_eq!(charts(&s, at), was);
    let moved = EditorSession::open(&s.save(FEATURES).expect("save")).expect("reopen");
    assert_eq!(charts(&moved, copy)[0].2, (40, 60, 300, 200));
    assert_eq!(charts(&moved, at), was);
    run(&mut s, "deleteChart", json!({ "id": id }));
    let bytes = s.save(FEATURES).expect("save");
    sound(&bytes);
    let gone = EditorSession::open(&bytes).expect("reopen");
    assert!(charts(&gone, copy).is_empty());
    assert_eq!(charts(&gone, at), was);
    assert!(shown(&gone, copy).iter().any(|d| d.starts_with("picture")));

    // Undo takes the copy away with all it has, Redo brings it back.
    for _ in 0..3 {
        step(&mut s, true);
    }
    assert_eq!(charts(&s, at), was);
    assert!(s.host().sheets.iter().all(|w| !w.name.ends_with("(2)")));
    step(&mut s, false);
    assert_eq!(charts(&s, copy), there);
    let bytes = s.save(FEATURES).expect("save");
    assert_eq!(charts(&EditorSession::open(&bytes).unwrap(), copy).len(), 1);
}

#[test]
fn a_copied_chart_follows_the_cells_and_the_name_of_its_sheet() {
    // Catches: a value typed on the copy that changes the source's chart and not the copy's, and a chart left behind when
    // rows are inserted or its sheet gets another name, on the copy and on a sheet of the file.
    let mut s = EditorSession::open(FEATURES).expect("open");
    let at = (0..s.host().sheets.len())
        .find(|i| !charts(&s, *i).is_empty())
        .expect("a sheet with a chart");
    run(&mut s, "duplicateSheet", json!({ "index": at }));
    // A copy of a copy too.
    run(&mut s, "duplicateSheet", json!({ "index": at + 1 }));
    for (sheet, name) in [(at, "First"), (at + 1, "The second"), (at + 2, "Third")] {
        run(
            &mut s,
            "renameSheet",
            json!({ "index": sheet, "name": name }),
        );
        run(
            &mut s,
            "insertRows",
            json!({ "sheet": sheet, "at": 0, "count": sheet + 1 }),
        );
    }
    let bytes = s.save(FEATURES).expect("save");
    sound(&bytes);
    let again = EditorSession::open(&bytes).expect("reopen");
    let file = EditorSession::open(FEATURES).expect("open");
    let was = charts(&file, at);
    let first = formulas(&was[0].1);
    for (sheet, name) in [(at, "First"), (at + 1, "'The second'"), (at + 2, "Third")] {
        for s in [&s, &again] {
            let now = charts(s, sheet);
            for (f, was) in formulas(&now[0].1).iter().zip(&first) {
                let (to, cells) = f.rsplit_once('!').expect("a sheet");
                assert_eq!(to, name);
                let row = |f: &str| -> usize {
                    let start = f.rsplit('!').next().unwrap().split(':').next().unwrap();
                    start.rsplit('$').next().unwrap().parse().unwrap()
                };
                assert_eq!(row(cells), row(was) + sheet + 1, "{f} was {was}");
            }
        }
    }
}

#[test]
fn a_chart_made_here_and_the_names_of_the_sheet_are_copied() {
    // Catches: a chart from Insert Chart that isn't on the copy, and formulas of the copy that use a name of the sheet and
    // show #NAME? because the copy has no such name; the print titles were lost the same way.
    let mut s = EditorSession::open(COMPS).expect("open");
    let own = s.host().sheets[0].name.clone();
    run(
        &mut s,
        "insertChart",
        json!({ "sheet": 0, "range": "C4:C9", "kind": "column" }),
    );
    let quoted = nitro_xml_xlsx::edit::sheet_refs::quote_sheet(&own);
    run(
        &mut s,
        "defineName",
        json!({ "name": "OwnRate", "formula": format!("={quoted}!$A$1"), "localSheet": 0 }),
    );
    run(
        &mut s,
        "setPrintTitles",
        json!({ "sheet": 0, "rows": "1:1" }),
    );
    run(&mut s, "duplicateSheet", json!({ "index": 0 }));
    let copy = nitro_xml_xlsx::edit::sheet_refs::quote_sheet(&s.host().sheets[1].name);
    let bytes = s.save(COMPS).expect("save");
    sound(&bytes);
    for s in [&s, &EditorSession::open(&bytes).expect("reopen")] {
        let (here, there) = (charts(s, 0), charts(s, 1));
        assert_eq!((here.len(), there.len()), (1, 1));
        assert_eq!(here[0].2, there[0].2);
        assert!(formulas(&there[0].1).iter().all(|f| f.starts_with(&copy)));
        for name in ["OwnRate", "_xlnm.Print_Titles"] {
            let all = &s.host().workbook.defined_names;
            let of = |sheet: u32| {
                all.iter()
                    .find(|n| n.name == name && n.local_sheet == Some(sheet))
                    .unwrap_or_else(|| panic!("{name} of {sheet}"))
            };
            assert!(of(0).formula.contains(&quoted));
            assert!(of(1).formula.contains(&copy), "{}", of(1).formula);
        }
    }
}

#[test]
fn a_diagram_is_copied_with_its_own_parts() {
    // Catches: SmartArt lost from the copy, or one data part shared by two diagrams.
    let mut s = EditorSession::open(SMARTART).expect("open");
    run(&mut s, "duplicateSheet", json!({ "index": 0 }));
    let bytes = s.save(SMARTART).expect("save");
    sound(&bytes);
    let again = EditorSession::open(&bytes).expect("reopen");
    assert!(!shown(&again, 0).is_empty());
    assert_eq!(shown(&again, 1), shown(&again, 0));
    assert_eq!(
        text(&bytes, "xl/diagrams/data2.xml"),
        text(SMARTART, "xl/diagrams/data1.xml")
    );
}

#[test]
fn every_sheet_of_the_test_files_can_be_duplicated_and_saved() {
    // Catches: a drawing with parts this editor does not know (controls, embedded objects, old anchors) that makes the
    // saved copy a damaged file or refuses the save, and a copy that changes the drawing it was made from.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../fixtures");
    let mut seen = 0;
    for dir in ["real/xlsx", "upstream/xlsx", "product-test/xlsx"] {
        for entry in std::fs::read_dir(format!("{root}/{dir}")).expect("fixtures") {
            let path = entry.expect("entry").path();
            let name = path.display().to_string();
            let bytes = std::fs::read(&path).expect("read");
            if bytes.len() > 400_000 {
                continue;
            }
            let Ok(mut s) = EditorSession::open(&bytes) else {
                continue;
            };
            let drawn = |s: &EditorSession| s.host().sheets.iter().any(|w| !w.drawings.is_empty());
            if !drawn(&s) {
                continue;
            }
            let was: Vec<_> = (0..s.host().sheets.len()).map(|i| shown(&s, i)).collect();
            for i in (0..was.len()).rev() {
                run(&mut s, "duplicateSheet", json!({ "index": i }));
            }
            let saved = s.save(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            sound(&saved);
            let again = EditorSession::open(&saved).unwrap_or_else(|e| panic!("{name}: {e}"));
            for (i, was) in was.iter().enumerate() {
                assert_eq!(&shown(&again, i * 2), was, "{name}: sheet {i}");
                assert_eq!(&shown(&again, i * 2 + 1), was, "{name}: the copy of {i}");
            }
            seen += 1;
        }
    }
    assert!(seen > 10, "{seen} files");
}
