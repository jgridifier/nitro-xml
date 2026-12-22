// SPDX-License-Identifier: MIT
//! Charts that came with the file, moved, changed and deleted (#1466): what the painter gets, undo, and the saved file.
use nitro_xml_opc::chart::{chart_data, describe_chart};
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::edit::file_charts::FILE_CHART_ID;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{DrawingAnchor, DrawingObject};
use serde_json::{json, Value};

/// A scatter chart in a two-cell anchor on the first sheet, whose data is on another.
const CITIES: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-DataTableCities.xlsx");

fn charts(s: &EditorSession) -> Vec<(usize, String, String, DrawingAnchor)> {
    let sheets = s.host().sheets.iter().enumerate();
    sheets
        .flat_map(|(i, sh)| sh.drawings.iter().map(move |d| (i, d)))
        .filter_map(|(i, d)| match d {
            DrawingObject::Chart {
                part_name,
                chart_xml,
                anchor,
                ..
            } => Some((i, part_name.clone(), chart_xml.clone(), anchor.clone())),
            _ => None,
        })
        .collect()
}

fn run(s: &mut EditorSession, id: &str, mut args: Value) {
    args["id"] = FILE_CHART_ID.into();
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn refusal(s: &mut EditorSession, id: &str, mut args: Value) -> String {
    args["id"] = FILE_CHART_ID.into();
    s.apply_raw(id, args).expect_err(id).to_string()
}

fn step(s: &mut EditorSession, back: bool) {
    let id = if back { "edit.undo" } else { "edit.redo" };
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect(id);
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut p = Package::open(bytes).expect("package");
    p.has(name)
        .then(|| p.text(name).expect("read").expect("text").to_owned())
}

/// The file in the forms other programs write a chart's place: `oneCellAnchor` with a size, and `absoluteAnchor`.
fn with_drawing(change: impl Fn(&str) -> String) -> Vec<u8> {
    let mut p = Package::open(CITIES).expect("package");
    let names: Vec<String> = p.part_names().map(str::to_owned).collect();
    let drawing = names
        .iter()
        .find(|n| n.starts_with("xl/drawings/drawing"))
        .expect("a drawing");
    let xml = p.text(drawing).unwrap().unwrap().to_owned();
    let mut w = nitro_xml_opc::write::PackageWriter::open(CITIES).expect("writer");
    w.replace(drawing, change(&xml).into_bytes());
    w.finish().expect("package")
}

fn drawing_of(bytes: &[u8]) -> String {
    part(bytes, "xl/drawings/drawing1.xml").expect("drawing")
}

#[test]
fn a_chart_of_the_file_moves_and_comes_back() {
    // Catches: a chart that jumps back on save, loses how it follows its cells or gets a second copy, an undo that leaves
    // it where it was dragged, and a save that rewrites the anchor of a chart that stands where it was.
    let mut s = EditorSession::open(CITIES).expect("open");
    let was = charts(&s);
    assert_eq!(was.len(), 1);
    run(
        &mut s,
        "setChartBox",
        json!({"x": 300, "y": 120, "w": 400, "h": 260}),
    );
    let there = s.host().any_chart_box(FILE_CHART_ID).expect("box");
    assert_eq!(there, (300, 120, 400, 260));
    run(&mut s, "nudgeChart", json!({"dx": -5, "dy": 0}));
    let bytes = s.save(CITIES).expect("save");
    let again = EditorSession::open(&bytes).expect("reopen");
    let now = charts(&again);
    assert_eq!(now.len(), 1);
    assert_eq!(
        again.host().any_chart_box(FILE_CHART_ID),
        Some((295, 120, 400, 260))
    );
    assert_eq!((&now[0].1, &now[0].2), (&was[0].1, &was[0].2), "its part");
    step(&mut s, true);
    step(&mut s, true);
    assert_eq!(charts(&s), was);
    let back = s.save(CITIES).expect("save");
    assert_eq!(drawing_of(&back), drawing_of(CITIES));
    step(&mut s, false);
    assert_eq!(
        s.host().any_chart_box(FILE_CHART_ID),
        Some((300, 120, 400, 260))
    );
}

#[test]
fn a_moved_chart_and_moved_rows_agree_on_where_it_is() {
    // Catches: inserted rows counted twice, or not at all, for a chart that was moved before or after them.
    for first in [true, false] {
        let mut s = EditorSession::open(CITIES).expect("open");
        let row = |s: &EditorSession| charts(s)[0].3.from.row;
        let at = charts(&s)[0].0;
        let insert = |s: &mut EditorSession| {
            s.apply_raw("insertRows", json!({"sheet": at, "at": 0, "count": 3}))
                .expect("insert");
        };
        if first {
            insert(&mut s);
        }
        run(
            &mut s,
            "setChartBox",
            json!({"x": 100, "y": 200, "w": 300, "h": 200}),
        );
        let put = row(&s);
        if !first {
            insert(&mut s);
            assert_eq!(row(&s), put + 3);
        }
        let here = charts(&s)[0].3.clone();
        let bytes = s.save(CITIES).expect("save");
        assert_eq!(charts(&EditorSession::open(&bytes).unwrap())[0].3, here);
    }
}

#[test]
fn other_kinds_of_anchor_can_be_moved_too() {
    // Catches: charts written by openpyxl and by Excel's "Don't move or size with cells" that can't be moved, or come back
    // in an anchor Excel would refuse.
    let marker = "<xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>2</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>";
    let size = "<xdr:ext cx=\"3810000\" cy=\"1905000\"/>";
    for (tag, place, edit_as) in [
        ("oneCellAnchor", format!("{marker}{size}"), "oneCell"),
        (
            "absoluteAnchor",
            format!("<xdr:pos x=\"952500\" y=\"952500\"/>{size}"),
            "absolute",
        ),
    ] {
        let bytes = with_drawing(|xml| {
            let from = xml.find("<xdr:from>").unwrap();
            let to = xml.find("</xdr:to>").unwrap() + "</xdr:to>".len();
            let open = xml[..from].rfind('<').unwrap();
            format!("{}<xdr:{tag}>{place}{}", &xml[..open], &xml[to..])
                .replace("</xdr:twoCellAnchor>", &format!("</xdr:{tag}>"))
        });
        let mut s = EditorSession::open(&bytes).expect("open");
        assert_eq!(
            s.host().any_chart_box(FILE_CHART_ID).map(|b| (b.2, b.3)),
            Some((400, 200)),
            "{tag}"
        );
        run(
            &mut s,
            "setChartBox",
            json!({"x": 64, "y": 40, "w": 320, "h": 160}),
        );
        let saved = s.save(&bytes).expect("save");
        let xml = drawing_of(&saved);
        assert!(
            xml.contains(&format!(
                "<xdr:twoCellAnchor editAs=\"{edit_as}\"><xdr:from>"
            )),
            "{xml}"
        );
        assert!(
            !xml.contains(tag) && xml.contains("<xdr:clientData"),
            "{xml}"
        );
        let again = EditorSession::open(&saved).expect("reopen");
        assert_eq!(
            again.host().any_chart_box(FILE_CHART_ID),
            Some((64, 40, 320, 160))
        );
        step(&mut s, true);
        assert_eq!(drawing_of(&s.save(&bytes).unwrap()), drawing_of(&bytes));
    }
}

#[test]
fn its_type_title_and_cells_change_and_the_rest_stays() {
    // Catches: Chart Design that does nothing for a chart of a file, a title change that loses the axis settings, a new
    // source range that isn't in the saved part, and a refusal that gives no reason.
    let mut s = EditorSession::open(CITIES).expect("open");
    let told = s.host().describe_chart(FILE_CHART_ID).expect("described");
    assert_eq!(
        (told["kind"].as_str(), told["sheet"].as_u64()),
        (Some("scatter"), Some(0))
    );
    run(&mut s, "setChartTitle", json!({"title": "Where they are"}));
    run(&mut s, "setChartLook", json!({"legend": "bottom"}));
    let xml = charts(&s)[0].2.clone();
    let now = describe_chart(&xml).expect("describe");
    assert_eq!(
        (&now["title"], &now["legend"]),
        (&json!("Where they are"), &json!("bottom"))
    );
    assert!(
        xml.contains("<c:max val=\"180\"/>"),
        "the axis keeps its bounds"
    );
    assert!(refusal(&mut s, "setChartLook", json!({"legend": "bottom"})).contains("already"));
    assert!(refusal(&mut s, "setChartType", json!({"kind": "scatter"})).contains("already"));

    let data = s.host().sheets.iter().position(|w| w.name == "Table");
    assert!(data.is_some(), "the sheet with the lists");
    run(&mut s, "setChartRange", json!({"range": "Table!C2:D8"}));
    run(&mut s, "setChartType", json!({"kind": "bar"}));
    let bytes = s.save(CITIES).expect("save");
    let saved = charts(&EditorSession::open(&bytes).expect("reopen"));
    let read = chart_data(&saved[0].2).expect("data");
    assert_eq!(read.series.len(), 1);
    assert_eq!(
        (read.series[0].name.as_str(), read.categories.len()),
        ("Latitude", 6)
    );
    assert!(
        saved[0].2.contains("<c:f>Table!$D$3:$D$8</c:f>"),
        "{}",
        saved[0].2
    );
    assert_eq!(
        s.host().describe_chart(FILE_CHART_ID).unwrap()["range"],
        "Table!C2:D8"
    );
    assert!(
        refusal(&mut s, "setChartRange", json!({"range": "Nowhere!A1:B2"})).contains("Nowhere")
    );
    for _ in 0..4 {
        step(&mut s, true);
    }
    assert_eq!(charts(&s), charts(&EditorSession::open(CITIES).unwrap()));
}

#[test]
fn a_deleted_chart_leaves_no_parts_and_undo_brings_it_back() {
    // Catches: a deleted chart that is still in the saved file, a relationship to a part that is gone (Excel repairs such a
    // file), and an undo that can't find the chart.
    let mut s = EditorSession::open(CITIES).expect("open");
    let was = charts(&s);
    run(&mut s, "deleteChart", json!({}));
    assert!(charts(&s).is_empty());
    assert!(refusal(&mut s, "deleteChart", json!({})).contains("There is no chart"));
    let bytes = s.save(CITIES).expect("save");
    let mut p = Package::open(&bytes).expect("package");
    let left: Vec<&str> = p.part_names().filter(|n| n.contains("charts/")).collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(!drawing_of(&bytes).contains("graphicFrame"));
    let rels = part(&bytes, "xl/drawings/_rels/drawing1.xml.rels").expect("rels");
    assert!(!rels.contains("charts/"), "{rels}");
    assert!(!p
        .text("[Content_Types].xml")
        .unwrap()
        .unwrap()
        .contains("/xl/charts/"));

    step(&mut s, true);
    assert_eq!(charts(&s), was);
    let back = s.save(CITIES).expect("save");
    assert_eq!(charts(&EditorSession::open(&back).unwrap()), was);
    step(&mut s, false);
    assert!(charts(&s).is_empty());

    // A new chart on the same sheet is written beside what is left.
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": 0, "row": 40, "col": 0, "rows": [["Q", "Units"], ["a", "1"], ["b", "2"]]}),
    )
    .expect("cells");
    s.apply_raw(
        "insertChart",
        json!({"sheet": 0, "range": "A41:B43", "kind": "column"}),
    )
    .expect("insert");
    let bytes = s.save(CITIES).expect("save");
    let now = charts(&EditorSession::open(&bytes).expect("reopen"));
    assert_eq!(now.len(), 1);
    assert!(now[0].2.contains("$B$42:$B$43"));
}

#[test]
fn a_chart_of_the_file_switches_its_rows_and_columns() {
    // Catches: Switch Row/Column on a chart from the file that loses the sheet its cells are on, or can't be taken back.
    let mut s = EditorSession::open(CITIES).expect("open");
    let was = charts(&s);
    let told = |s: &EditorSession| s.host().describe_chart(FILE_CHART_ID).expect("chart");
    // It reads two sheets: there is no one block to turn.
    let no = refusal(&mut s, "setChartRange", json!({"seriesIn": "rows"}));
    assert!(
        no.contains("chart_bad_range") && no.contains("one block"),
        "{no}"
    );
    run(
        &mut s,
        "setChartRange",
        json!({"range": "Table!D3:E14", "seriesIn": "columns"}),
    );
    let columns = charts(&s);
    let range = told(&s)["range"].clone();
    run(&mut s, "setChartRange", json!({"seriesIn": "rows"}));
    let now = told(&s);
    assert_eq!((&now["seriesIn"], &now["range"]), (&json!("rows"), &range));
    let bytes = s.save(CITIES).expect("save");
    let again = EditorSession::open(&bytes).expect("reopen");
    assert_eq!(told(&again)["seriesIn"], "rows");
    run(&mut s, "setChartRange", json!({"seriesIn": "columns"}));
    assert_eq!(charts(&s), columns);
    for _ in 0..3 {
        step(&mut s, true);
    }
    assert_eq!(charts(&s), was);
}
