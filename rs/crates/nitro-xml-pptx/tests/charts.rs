// SPDX-License-Identifier: MIT
//! Insert > Chart (#1434): a chart made in the editor is saved as PowerPoint saves one (graphic frame, chart part,
//! embedded workbook), so it draws on reopen and PowerPoint's Edit Data finds its numbers.
use std::io::Read;

use nitro_xml_opc::chart::parse_chart_space_xml;
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(part).expect("read").map(str::to_owned)
}

fn parts(bytes: &[u8], needle: &str) -> Vec<String> {
    let pkg = Package::open(bytes).expect("package");
    pkg.part_names()
        .filter(|n| n.contains(needle))
        .map(str::to_owned)
        .collect()
}

fn zip_entry(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut file = zip.by_name(name).ok()?;
    let mut out = Vec::new();
    file.read_to_end(&mut out).ok()?;
    Some(out)
}

fn chart_count(ed: &PptxEditor, slide: usize) -> usize {
    ed.session.host.slides[slide]
        .elements
        .iter()
        .filter(|e| e.type_ == "chart")
        .count()
}

#[test]
fn catches_inserted_chart_not_saved_as_powerpoint_chart() {
    // Catches: Insert > Chart saved with no chart part, no slide relationship, no content type override, no
    // embedded workbook (PowerPoint's Edit Data finds nothing), or series and categories that don't come back on
    // reopen; and undo not taking the chart back.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide 2");
    let before = chart_count(&ed, 1);
    run(&mut ed, "insert.chart", json!({"kind": "column"}));
    assert_eq!(chart_count(&ed, 1), before + 1);
    let saved = ed.save().expect("save");

    let charts = parts(&saved, "ppt/charts/chart");
    let chart_part = charts
        .iter()
        .find(|p| p.ends_with(".xml") && !p.contains("_rels"))
        .unwrap_or_else(|| panic!("chart part: {charts:?}"))
        .clone();
    let ct = text(&saved, "[Content_Types].xml").expect("content types");
    assert!(
        ct.contains(&format!(
            "/{chart_part}\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\""
        )),
        "{ct}"
    );
    assert!(ct.contains("Extension=\"xlsx\""), "{ct}");
    let slide_rels = text(&saved, "ppt/slides/_rels/slide2.xml.rels").expect("slide rels");
    let file = chart_part.rsplit('/').next().unwrap();
    assert!(
        slide_rels.contains(&format!("Target=\"../charts/{file}\"")),
        "{slide_rels}"
    );
    let slide = text(&saved, "ppt/slides/slide2.xml").expect("slide");
    assert!(
        slide.contains("uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"")
            && slide.contains("c:chart"),
        "{slide}"
    );

    let xml = text(&saved, &chart_part).expect("chart xml");
    let space = parse_chart_space_xml(&xml).chart_space;
    let group = &space.plot_area.groups[0];
    assert_eq!(group.element, "barChart");
    assert_eq!(group.series.len(), 3);
    let first = serde_json::to_string(&group.series[0]).unwrap();
    assert!(
        first.contains("Category 1") && first.contains("4.3"),
        "{first}"
    );
    assert!(space.external_data_rel_id.is_some());

    let chart_rels_name = format!(
        "{}_rels/{file}.rels",
        chart_part.strip_suffix(file).unwrap()
    );
    let chart_rels = text(&saved, &chart_rels_name).expect("chart rels");
    let book = chart_rels
        .split("Target=\"../embeddings/")
        .nth(1)
        .and_then(|t| t.split('"').next())
        .unwrap_or_else(|| panic!("{chart_rels}"));
    let xlsx = zip_entry(&saved, &format!("ppt/embeddings/{book}")).expect("embedded workbook");
    let sheet = zip_entry(&xlsx, "xl/worksheets/sheet1.xml").expect("sheet");
    let sheet = String::from_utf8(sheet).unwrap();
    assert!(
        sheet.contains("Series 1") && sheet.contains("Category 4") && sheet.contains("<v>4.3</v>"),
        "{sheet}"
    );

    // Reopen: the chart is a chart element pointing at the part.
    let reopened = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(chart_count(&reopened, 1), before + 1);

    run(&mut ed, "edit.undo", json!({}));
    assert_eq!(chart_count(&ed, 1), before);
    let undone = ed.save().expect("save");
    assert!(
        parts(&undone, "ppt/charts/chart").len() == parts(PLAIN, "ppt/charts/chart").len(),
        "undo left a chart part"
    );
}

#[test]
fn catches_edit_data_and_type_change_lost() {
    // Catches: Edit Data or Change Chart Type on an inserted chart not reaching the saved part, a pie keeping
    // axes, or a series with the wrong number of values accepted.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    run(&mut ed, "insert.chart-line", json!({}));
    run(
        &mut ed,
        "chart.edit-data",
        json!({"title": "Revenue", "categories": ["Q1", "Q2"], "series": [{"name": "North", "values": [10, null]}]}),
    );
    let bad = ed.dispatch_command(
        "chart.edit-data",
        &json!({"series": [{"name": "South", "values": [1, 2, 3]}]}),
    );
    assert!(bad.is_err(), "three values for two categories accepted");
    run(&mut ed, "chart.type", json!({"kind": "pie"}));
    let saved = ed.save().expect("save");
    let chart_part = parts(&saved, "ppt/charts/chart")
        .into_iter()
        .find(|p| p.ends_with(".xml") && !p.contains("_rels"))
        .expect("chart part");
    let xml = text(&saved, &chart_part).expect("chart xml");
    let space = parse_chart_space_xml(&xml).chart_space;
    assert_eq!(space.plot_area.groups[0].element, "pieChart");
    assert!(space.plot_area.axes.is_empty(), "pie with axes");
    let series = serde_json::to_string(&space.plot_area.groups[0].series).unwrap();
    assert!(
        series.contains("North") && series.contains("Q2"),
        "{series}"
    );
    assert!(xml.contains("Revenue"), "{xml}");
}

/// Every chart part with its embedded workbook's first sheet, in part order.
fn chart_parts(saved: &[u8]) -> Vec<(String, String, String)> {
    parts(saved, "ppt/charts/chart")
        .into_iter()
        .filter(|p| p.ends_with(".xml") && !p.contains("_rels"))
        .map(|part| {
            let mut pkg = Package::open(saved).expect("package");
            let xml = pkg.text(&part).expect("read").expect("chart").to_owned();
            let rels = pkg.rels(&part).expect("rels").clone();
            let book = rels
                .values()
                .find(|r| r.type_.ends_with("/package"))
                .and_then(|r| pkg.target(&part, r))
                .expect("embedded workbook");
            let book = zip_entry(saved, &book).expect("workbook bytes");
            let sheet = zip_entry(&book, "xl/worksheets/sheet1.xml").expect("sheet");
            (part, xml, String::from_utf8(sheet).unwrap())
        })
        .collect()
}

/// A saved deck, opened again, with its one chart (on slide 1) selected.
fn deck_with_a_file_chart() -> PptxEditor {
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    run(&mut ed, "insert.chart", json!({"kind": "column"}));
    let mut ed = PptxEditor::open(&ed.save().expect("save")).expect("reopen");
    select_chart(&mut ed, 0);
    ed
}

fn select_chart(ed: &mut PptxEditor, slide: u32) {
    ed.set_slide(slide).expect("slide");
    let id = ed.session.host.slides[slide as usize]
        .elements
        .iter()
        .find(|e| e.type_ == "chart")
        .map(|e| e.id.clone())
        .expect("chart");
    ed.selection.select(std::iter::once(id));
}

#[test]
fn catches_chart_from_the_file_that_cannot_be_changed() {
    // Catches: Change Chart Type, Edit Data or the legend refused on a chart that came with the deck (#1449), the
    // change written to a second part (the old chart stays in the file), numbers that don't reach the workbook
    // PowerPoint opens for Edit Data, or an undo that leaves the change in the saved deck.
    let mut ed = deck_with_a_file_chart();
    let untouched = ed.save().expect("save");
    run(&mut ed, "chart.type", json!({"kind": "bar-stacked"}));
    run(&mut ed, "chart.legend", json!({"value": "right"}));
    run(&mut ed, "chart.labels", json!({"value": "value"}));
    run(&mut ed, "chart.gridlines", json!({}));
    run(
        &mut ed,
        "chart.titles",
        json!({"title": "Revenue", "valueTitle": "$m"}),
    );
    run(
        &mut ed,
        "chart.edit-data",
        json!({"series": [
            {"name": "Series 1", "values": [4.3, 2.5, 3.5, 99.5]},
            {"name": "Series 2", "values": [2.4, 4.4, 1.8, 2.8]},
            {"name": "Series 3", "values": [2, 2, 3, 5]},
        ]}),
    );
    let saved = ed.save().expect("save");
    let list = chart_parts(&saved);
    assert_eq!(list.len(), 1, "the part is changed in place");
    let (_, xml, sheet) = &list[0];
    let told = nitro_xml_opc::chart::describe_chart(xml).expect("describe");
    assert_eq!(
        told,
        json!({
            "kind": "bar-stacked", "title": "Revenue", "legend": "right", "labels": "value", "gridlines": false,
            "axes": true, "categoryTitle": null, "valueTitle": "$m",
        })
    );
    assert!(xml.contains("<c:v>99.5</c:v>"), "{xml}");
    assert!(sheet.contains("<c r=\"B5\"><v>99.5</v></c>"), "{sheet}");
    assert_eq!(
        chart_count(&PptxEditor::open(&saved).expect("reopen"), 0),
        1
    );

    // One more category and series: the workbook is laid out for them.
    run(
        &mut ed,
        "chart.edit-data",
        json!({"categories": ["2024", "2025"], "series": [
            {"name": "A", "values": [1, 2]}, {"name": "B", "values": [3, null]},
            {"name": "C", "values": [5, 6]}, {"name": "D", "values": [7, 8]},
        ]}),
    );
    let (_, xml, sheet) = chart_parts(&ed.save().expect("save")).remove(0);
    assert!(xml.contains("<c:f>Sheet1!$E$2:$E$3</c:f>"), "{xml}");
    assert!(sheet.contains("<c r=\"E3\"><v>8</v></c>"), "{sheet}");

    for _ in 0..7 {
        run(&mut ed, "edit.undo", json!({}));
    }
    let back = chart_parts(&ed.save().expect("save"));
    assert_eq!(
        back,
        chart_parts(&untouched),
        "undo gives the file's chart back"
    );
}

#[test]
fn catches_a_copied_chart_changing_with_the_one_it_was_copied_from() {
    // Catches: a chart duplicated on its slide, or on a duplicated slide, that shares the original's part, so changing
    // one changes both; and a copy whose Edit Data opens the original's workbook.
    let mut ed = deck_with_a_file_chart();
    run(&mut ed, "home.duplicate", json!({}));
    run(&mut ed, "chart.type", json!({"kind": "line"}));
    ed.session
        .run(
            "duplicate slide",
            nitro_xml_opc::edit::ChangeKind::Structure,
            vec![nitro_xml_opc::edit::EditScope::Workbook],
            |host| -> Result<(), nitro_xml_opc::edit::EditError> {
                host.duplicate_slide(0)
                    .map(|_| ())
                    .map_err(|e| nitro_xml_opc::edit::EditError::Other { message: e })
            },
        )
        .expect("duplicate slide");
    select_chart(&mut ed, 1);
    run(&mut ed, "chart.type", json!({"kind": "pie"}));
    let saved = ed.save().expect("save");
    let mut reopened = PptxEditor::open(&saved).expect("reopen");
    let kinds = |ed: &mut PptxEditor, slide: u32| -> Vec<Value> {
        let host = &ed.session.host;
        host.slides[slide as usize]
            .elements
            .iter()
            .filter(|e| e.type_ == "chart")
            .map(|e| host.chart_xml(slide, &e.id).expect("chart"))
            .map(|x| nitro_xml_opc::chart::describe_chart(&x).expect("describe")["kind"].clone())
            .collect()
    };
    assert_eq!(kinds(&mut reopened, 0), [json!("column"), json!("line")]);
    assert_eq!(kinds(&mut reopened, 1), [json!("pie"), json!("line")]);
    let files: std::collections::BTreeSet<String> =
        parts(&saved, "ppt/embeddings/").into_iter().collect();
    assert!(files.len() >= chart_parts(&saved).len(), "{files:?}");
}

#[test]
fn catches_real_decks_whose_charts_break_when_changed() {
    // Catches: charts of real decks (their own styles, 3-D, stacked, scatter, dates) that a type, legend or label change
    // turns into a part the parser can't read, or whose data can't be read at all.
    for name in [
        "real/pptx/python-pptx-cht-charts.pptx",
        "real/pptx/python-pptx-cht-chart-type.pptx",
        "upstream/pptx/098b900e8f10_chart-gallery.pptx",
        "upstream/pptx/2789ff8d6772_three-d-charts.pptx",
        "upstream/pptx/80e6e30ea597_chart-style-palette.pptx",
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(name);
        let mut ed = PptxEditor::open(&std::fs::read(&path).expect(name)).expect("open");
        let host = &ed.session.host;
        // Waterfall, treemap and the like are another kind of part, which only opens and saves.
        let targets: Vec<(u32, String)> = host
            .slides
            .iter()
            .enumerate()
            .flat_map(|(i, s)| {
                s.elements
                    .iter()
                    .filter(|e| e.file_chart.is_some())
                    .map(move |e| (i as u32, e.id.clone()))
            })
            .filter(|(slide, id)| host.chart_xml(*slide, id).is_ok())
            .collect();
        assert!(!targets.is_empty(), "{name} has charts");
        for (slide, id) in &targets {
            ed.set_slide(*slide).expect("slide");
            ed.selection.select(std::iter::once(id.clone()));
            for (cmd, value) in [
                ("chart.type", "column-stacked"),
                ("chart.legend", "top"),
                ("chart.labels", "value"),
            ] {
                run(&mut ed, cmd, json!({ "value": value }));
            }
        }
        let saved = ed.save().expect("save");
        let again = PptxEditor::open(&saved).expect("reopen");
        for (slide, id) in &targets {
            let xml = again.session.host.chart_xml(*slide, id).expect("chart");
            let told = nitro_xml_opc::chart::describe_chart(&xml).expect("describe");
            assert_eq!(told["kind"], "column-stacked", "{name} {id}");
            assert_eq!(told["legend"], "top", "{name} {id}");
            let data = nitro_xml_opc::chart::chart_data(&xml).expect("data");
            assert!(!data.series.is_empty(), "{name} {id}");
            let space = parse_chart_space_xml(&xml).chart_space;
            assert_eq!(space.plot_area.axes.len(), 2, "{name} {id}");
        }
    }
}

#[test]
#[ignore = "writes target/chart-insert.pptx for a manual look"]
fn write_sample() {
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    run(&mut ed, "insert.chart", json!({"kind": "column"}));
    std::fs::write("/tmp/chart-insert.pptx", ed.save().unwrap()).unwrap();
}

#[test]
fn switch_row_column_turns_series_into_categories() {
    // Catches: values that change places wrongly, a workbook that still has the old layout, a second switch that doesn't
    // give the first chart back, and a scatter chart whose points are torn apart.
    let data = |ed: &mut PptxEditor| {
        let (_, xml, _) = chart_parts(&ed.save().expect("save")).remove(0);
        nitro_xml_opc::chart::chart_data(&xml).expect("data")
    };
    let mut ed = deck_with_a_file_chart();
    let first = data(&mut ed);
    run(&mut ed, "chart.switch", json!({}));
    let turned = data(&mut ed);
    let names: Vec<&str> = first.series.iter().map(|s| &s.name[..]).collect();
    assert_eq!(turned.categories, names);
    assert_eq!(turned.series.len(), first.categories.len());
    for (i, s) in turned.series.iter().enumerate() {
        assert_eq!(s.name, first.categories[i]);
        let column: Vec<_> = first.series.iter().map(|f| f.values[i]).collect();
        assert_eq!(s.values, column);
    }
    run(&mut ed, "chart.switch", json!({}));
    assert_eq!(data(&mut ed), first);
    run(&mut ed, "edit.undo", json!({}));
    assert_eq!(data(&mut ed), turned, "one step each");

    run(&mut ed, "chart.type", json!({ "kind": "scatter" }));
    assert!(ed.dispatch_command("chart.switch", &json!({})).is_err());
}
