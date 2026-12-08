// SPDX-License-Identifier: MIT
//! Format Cells, Number tab: an applied format code reaches styles.xml the way Excel writes it.
mod common;

use common::{part, workbook};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::numfmt::{format_value, CellValue, FormatOptions};
use nitro_xml_xlsx::styles::style_at;
use nitro_xml_xlsx::write::save_xlsx;

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    SelectionTarget {
        sheet: 0,
        row: r.start.row,
        col: r.start.col,
        range: range.to_owned(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    }
}

fn code_at(host: &XlsxHost, row: u32) -> String {
    let id = host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == 0)
        .and_then(|c| c.style_id);
    style_at(&host.workbook.styles, id).num_fmt.clone()
}

#[test]
fn applied_formats_save_with_excels_ids_and_no_duplicates() {
    // Catches: a built-in code declared again under a new id, one custom code declared once per cell range, or an
    // applied code lost when styles.xml is rewritten (the file then shows another format in Excel).
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    for (range, code) in [
        ("A1:A2", "0.00%"),
        ("A3:A4", "0.0%"),
        ("A5", "0.0%"),
        ("A6", "#,##0_);[Red](#,##0)"),
    ] {
        ed.dispatch_chrome(&format!("format.number:{code}"), &target(range))
            .unwrap();
    }
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let styles = part(&saved, "xl/styles.xml");
    assert_eq!(styles.matches("formatCode=\"0.0%\"").count(), 1, "{styles}");
    assert!(styles.contains("<numFmts count=\"1\">"), "{styles}");
    assert!(styles.contains("numFmtId=\"10\""), "0.00% is built-in 10");
    assert!(
        styles.contains("numFmtId=\"38\""),
        "#,##0_);[Red](#,##0) is built-in 38"
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    let codes: Vec<String> = (0..6).map(|r| code_at(&reopened, r)).collect();
    assert_eq!(
        codes,
        [
            "0.00%",
            "0.00%",
            "0.0%",
            "0.0%",
            "0.0%",
            "#,##0_);[Red](#,##0)"
        ]
    );
    let shown = format_value(
        &CellValue::Number(0.1234),
        &codes[2],
        &FormatOptions {
            date1904: false,
            width: None,
            measure: None,
        },
    );
    assert_eq!(shown.text, "12.3%");
    // One undo step per OK.
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(code_at(ed.host(), 5), "General");
    assert_eq!(code_at(ed.host(), 4), "0.0%");
}

#[test]
fn a_refused_code_changes_nothing_and_says_why() {
    // Catches: an invalid custom code stored anyway (Excel reports the saved file as damaged) or refused with no
    // message for the dialog to show.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let err = ed
        .dispatch_chrome("format.number:0 \"K", &target("A1"))
        .expect_err("refused");
    assert!(
        err.to_string().contains("cannot use the number format"),
        "{err}"
    );
    assert_eq!(code_at(ed.host(), 0), "General");
    assert_eq!(ed.host().workbook.styles.len(), 1, "no style was interned");
    // A typed letter is not refused: Excel's Custom box makes it a literal.
    ed.dispatch_chrome("format.number:0 K", &target("A1"))
        .unwrap();
    assert_eq!(code_at(ed.host(), 0), "0 \\K");
}

#[test]
fn increase_and_decrease_decimal_step_the_active_cells_format() {
    // Catches: the buttons stepping each cell by itself (a mixed selection keeps mixed decimals) or ignoring a
    // General cell's shown decimals.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.dispatch_chrome("home.decimal-increase", &target("A1:A3"))
        .unwrap();
    assert_eq!(
        (code_at(ed.host(), 0), code_at(ed.host(), 2)),
        ("0.0".into(), "0.0".into())
    );
    ed.dispatch_chrome("home.decimal-increase", &target("A1"))
        .unwrap();
    ed.dispatch_chrome("home.decimal-decrease", &target("A1:A2"))
        .unwrap();
    assert_eq!(
        (code_at(ed.host(), 0), code_at(ed.host(), 1)),
        ("0.0".into(), "0.0".into())
    );
}

fn xlsx_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            xlsx_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "xlsx") {
            out.push(path);
        }
    }
}

#[test]
fn every_number_format_in_the_fixture_corpus_is_accepted() {
    // Catches: the validator refusing a code Excel itself wrote (locale, system, DBNum, colour or condition
    // brackets), which would make applying a format copied from a real file fail.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut files = Vec::new();
    xlsx_files(&root.join("fixtures"), &mut files);
    xlsx_files(&root.join("demo"), &mut files);
    let mut codes = std::collections::BTreeSet::new();
    let mut read = 0;
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        let Ok(mut package) = nitro_xml_opc::opc::Package::open(&bytes) else {
            continue; // deliberately malformed fuzz inputs
        };
        let Ok(Some(styles)) = package.text("xl/styles.xml").map(|t| t.map(str::to_owned)) else {
            continue;
        };
        read += 1;
        for chunk in styles.split("<numFmt ").skip(1) {
            let Some(at) = chunk.find("formatCode=\"") else {
                continue;
            };
            let rest = &chunk[at + 12..];
            let raw = &rest[..rest.find('"').unwrap_or(rest.len())];
            let code = raw
                .replace("&quot;", "\"")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&apos;", "'")
                .replace("&amp;", "&");
            codes.insert(code);
        }
    }
    assert!(
        read >= 20 && codes.len() >= 20,
        "{read} files, {} codes",
        codes.len()
    );
    eprintln!("{} distinct codes in {read} files", codes.len());
    for code in &codes {
        nitro_xml_xlsx::numfmt::choices::validate(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    }
}
