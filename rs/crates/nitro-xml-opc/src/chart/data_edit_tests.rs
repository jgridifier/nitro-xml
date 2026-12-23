// SPDX-License-Identifier: MIT
use super::*;
use crate::chart::parse_chart_space_xml;
use crate::chart::restyle::file_chart;
use crate::chart::workbook::{add_data_sheet, patch_workbook, sheet_count};

fn series(name: &str, values: &[f64]) -> ChartDataSeries {
    ChartDataSeries {
        name: name.into(),
        values: values.iter().map(|v| Some(*v)).collect(),
    }
}

#[test]
fn new_values_go_into_the_caches_and_name_their_cells() {
    // Catches: an edited value that shows in the chart but not in the workbook PowerPoint opens for Edit Data, a
    // category edit that rewrites the formulas, or a series colour lost with the data.
    let xml = file_chart();
    let mut data = chart_data(&xml).expect("read");
    assert_eq!(data.categories, ["Q1", "Q2"]);
    assert_eq!(
        data.series,
        [series("Rev", &[4.0, 5.0]), series("Cost", &[4.0, 5.0])]
    );
    assert_eq!(
        data_cells(&xml, &data).unwrap(),
        Some(vec![]),
        "no change, no cells"
    );
    assert_eq!(
        chart_data(&set_chart_data(&xml, &data, None).unwrap()).unwrap(),
        data
    );

    data.series[0].values[1] = Some(7.5);
    data.series[1].values[0] = None;
    data.categories[0] = "Q1 & Q2".into();
    let cells = data_cells(&xml, &data).unwrap().expect("same shape");
    let at = |row, col| {
        cells
            .iter()
            .filter(|c| (c.row, c.col) == (row, col) && c.sheet == "Sheet1")
            .map(|c| c.value.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(at(1, 0), [CellValue::Text("Q1 & Q2".into())]);
    assert_eq!(at(2, 1), [CellValue::Number(7.5)]);
    assert_eq!(at(1, 1), [CellValue::Empty]);
    let next = set_chart_data(&xml, &data, None).expect("set");
    assert_eq!(chart_data(&next).unwrap(), data);
    assert!(next.contains("112233") && next.contains("445566"));
    assert!(next.contains("Sheet1!$B$2:$B$3") && next.contains("Q1 &amp; Q2"));
    assert!(parse_chart_space_xml(&next).issues.is_empty());
}

#[test]
fn another_shape_of_data_points_at_the_workbook_written_for_it() {
    // Catches: an added series sharing its order or colour with the last one (Office drops one of them), formulas
    // that still name the old range, or a combo chart left with an empty plot when its line's series goes.
    let xml = file_chart();
    let data = ChartData {
        categories: ["a", "b", "c"].map(String::from).to_vec(),
        series: vec![
            series("Rev", &[1.0, 2.0, 3.0]),
            series("Cost", &[4.0, 5.0, 6.0]),
            series("Net", &[7.0, 8.0, 9.0]),
        ],
    };
    assert_eq!(data_cells(&xml, &data).unwrap(), None);
    let next = set_chart_data(&xml, &data, Some("Sheet1")).expect("set");
    assert_eq!(chart_data(&next).unwrap(), data);
    for f in ["$A$2:$A$4", "$B$2:$B$4", "$D$2:$D$4", "$D$1"] {
        assert!(next.contains(&format!("<c:f>Sheet1!{f}</c:f>")), "{f}");
    }
    assert_eq!(next.matches("<c:order val=\"2\"/>").count(), 1);
    assert_eq!(
        next.matches("445566").count(),
        1,
        "the new series has its own colour"
    );
    assert!(next.contains("accent3"));
    assert!(parse_chart_space_xml(&next).issues.is_empty());

    let change = crate::chart::ChartChange {
        kind: Some("combo-secondary".into()),
        ..Default::default()
    };
    let combo = crate::chart::change_chart(&next, &change).unwrap();
    let mut fewer = data.clone();
    fewer.series.truncate(2);
    let left = set_chart_data(&combo, &fewer, Some("Sheet1")).expect("fewer");
    assert!(!left.contains("lineChart"), "no empty plot stays");
    assert_eq!(left.matches("Ax><c:axId").count(), 2, "nor its axes");
    assert_eq!(chart_data(&left).unwrap(), fewer);
}

#[test]
fn only_plain_ranges_name_cells() {
    // Catches: a value written into the wrong cell because a named range, two areas or another workbook was guessed at.
    assert_eq!(
        cells_of("'P&L ''26'!$C$3:$E$3"),
        Some(("P&L '26".into(), vec![(2, 2), (2, 3), (2, 4)]))
    );
    assert_eq!(
        cells_of("Sheet1!$AA$10"),
        Some(("Sheet1".into(), vec![(9, 26)]))
    );
    for bad in [
        "Sales",
        "(Sheet1!$A$1:$A$2,Sheet1!$C$1)",
        "[1]Sheet1!$A$1:$A$3",
        "Sheet1!$A$1:$B$4",
    ] {
        assert_eq!(cells_of(bad), None, "{bad}");
    }
}

fn book(sheet: &str, extra: &str) -> Vec<u8> {
    let parts: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/></Types>"#.to_vec()),
        ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec()),
        ("xl/workbook.xml", format!(r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/>{extra}</sheets></workbook>"#).into_bytes()),
        ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#.to_vec()),
        ("xl/calcChain.xml", br#"<?xml version="1.0"?><calcChain xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><c r="B3" i="1"/></calcChain>"#.to_vec()),
        ("xl/worksheets/sheet1.xml", format!(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{sheet}</worksheet>"#).into_bytes()),
    ];
    crate::write::new_package(&parts).expect("package")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    crate::opc::Package::open(bytes)
        .expect("open")
        .text(name)
        .expect("read")
        .map(str::to_owned)
}

#[test]
fn values_reach_the_embedded_workbook_without_disturbing_it() {
    // Catches: PowerPoint's Edit Data bringing the old numbers back, a cell written out of order (Excel repairs the
    // sheet), a cell's format lost, or a formula's calcChain entry left behind (another repair).
    let bytes = book(
        r#"<sheetData><row r="1"><c r="B1" t="s"><v>0</v></c></row><row r="3" ht="20"><c r="A3" s="2"/><c r="B3" s="5"><f>1+1</f><v>2</v></c><c r="D3"><v>9</v></c></row></sheetData>"#,
        "",
    );
    let cell = |row, col, value| DataCell {
        sheet: "sheet1".into(),
        row,
        col,
        value,
    };
    let next = patch_workbook(
        &bytes,
        &[
            cell(2, 1, CellValue::Number(7.25)),
            cell(2, 2, CellValue::Number(3.0)),
            cell(1, 0, CellValue::Text("Q&1".into())),
        ],
    )
    .expect("patch");
    let sheet = part(&next, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains(r#"<row r="1"><c r="B1" t="s"><v>0</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t xml:space="preserve">Q&amp;1</t></is></c></row><row r="3" ht="20"><c r="A3" s="2"/><c r="B3" s="5"><v>7.25</v></c><c r="C3"><v>3</v></c><c r="D3"><v>9</v></c></row>"#), "{sheet}");
    assert!(part(&next, "xl/calcChain.xml").is_none());
    assert!(!part(&next, "xl/_rels/workbook.xml.rels")
        .unwrap()
        .contains("calcChain"));
    let elsewhere = DataCell {
        sheet: "Model".into(),
        ..cell(0, 0, CellValue::Empty)
    };
    assert!(patch_workbook(&bytes, &[elsewhere]).is_err());
}

#[test]
fn a_bigger_workbook_gets_a_sheet_for_the_new_data() {
    // Catches: a model embedded with the chart being replaced by the chart's few numbers.
    let bytes = book("<sheetData/>", "");
    let data = ChartData {
        categories: vec!["a".into()],
        series: vec![series("S", &[1.5])],
    };
    let (next, name) = add_data_sheet(&bytes, &data).expect("add");
    assert_eq!(name, "ChartData");
    let (again, second) = add_data_sheet(&next, &data).expect("add again");
    assert_eq!(second, "ChartData2");
    assert_eq!(sheet_count(&again).unwrap(), 3);
    assert!(part(&again, "xl/worksheets/sheet3.xml")
        .unwrap()
        .contains("<c r=\"B2\"><v>1.5</v></c>"));
}

#[test]
fn a_chart_can_be_pointed_at_other_cells_and_be_written_without_a_prefix() {
    // Catches: a new source range whose formulas stay at the old cells, category cells left behind when the new range has
    // none, and a chart saved by a Python library that can't be changed at all.
    let plain = file_chart()
        .replace("<c:", "<")
        .replace("</c:", "</")
        .replace("xmlns:c=", "xmlns=");
    assert!(!plain.contains("c:"), "{plain}");
    let data = ChartData {
        categories: vec!["East".into(), "West".into(), "North".into()],
        series: vec![series("Units", &[1.0, 2.0, 3.0])],
    };
    let mut cells = ChartCells {
        categories: Some("Sales!$A$2:$A$4".into()),
        series: vec![(Some("Sales!$B$1".into()), "Sales!$B$2:$B$4".into())],
    };
    let next = set_chart_cells(&plain, &data, &cells).expect("change");
    let parsed = parse_chart_space_xml(&next);
    assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);
    assert_eq!(chart_data(&next).unwrap(), data);
    for f in ["Sales!$A$2:$A$4", "Sales!$B$1", "Sales!$B$2:$B$4"] {
        assert_eq!(
            next.matches(&format!("<c:f>{f}</c:f>")).count(),
            1,
            "{next}"
        );
    }
    assert_eq!(next.matches("<c:f>").count(), 3, "no other formula stays");

    cells.categories = None;
    let bare = set_chart_cells(&next, &data, &cells).expect("no categories");
    assert!(!bare.contains("<c:cat>"));
    cells.categories = Some("Sales!$A$2:$A$4".into());
    let back = set_chart_cells(&bare, &data, &cells).expect("and back");
    assert_eq!(chart_data(&back).unwrap(), data);
}
