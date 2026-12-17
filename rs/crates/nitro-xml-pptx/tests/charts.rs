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
    // axes, a series with the wrong number of values accepted, or a chart from the file being rewritten.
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

    // A chart that came with the file is not rewritten.
    let mut reopened = PptxEditor::open(&saved).expect("reopen");
    let id = reopened.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "chart")
        .map(|e| e.id.clone())
        .expect("chart");
    reopened.selection.select(std::iter::once(id));
    assert!(reopened
        .dispatch_command("chart.type", &json!({"kind": "bar"}))
        .is_err());
}

#[test]
#[ignore = "writes target/chart-insert.pptx for a manual look"]
fn write_sample() {
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    run(&mut ed, "insert.chart", json!({"kind": "column"}));
    std::fs::write("/tmp/chart-insert.pptx", ed.save().unwrap()).unwrap();
}
