// SPDX-License-Identifier: MIT
#![cfg(not(target_arch = "wasm32"))]

//! Streaming xlsx → CSV (#744). Each `tests/golden/csv/<case>.sheet.xml` (+ optional
//! `<case>.sst.xml`) is wrapped into a minimal workbook and must produce `<case>.csv` byte for
//! byte. A case name ending `_1904` uses the 1904 date system.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use nitro_xml_xlsx::csv_export::{export_sheet_csv, CsvError, CsvSession, SheetSelector};

const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="2"><numFmt numFmtId="165" formatCode="h:mm:ss"/><numFmt numFmtId="166" formatCode="yyyy\-mm\-dd\ hh:mm:ss"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="5"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="2" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#;

fn build_xlsx(sheet_xml: &str, sst: Option<&str>, date1904: bool) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, body: &str| {
        zw.start_file(name, opts).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    };
    put(
        "[Content_Types].xml",
        &format!(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{}</Types>"#,
            if sst.is_some() {
                r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#
            } else {
                ""
            }
        ),
    );
    put(
        "_rels/.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    );
    put(
        "xl/workbook.xml",
        &format!(
            r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><workbookPr{}/><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            if date1904 { r#" date1904="1""# } else { "" }
        ),
    );
    put(
        "xl/_rels/workbook.xml.rels",
        &format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>{}</Relationships>"#,
            if sst.is_some() {
                r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#
            } else {
                ""
            }
        ),
    );
    put("xl/styles.xml", STYLES);
    put("xl/worksheets/sheet1.xml", sheet_xml);
    if let Some(s) = sst {
        put("xl/sharedStrings.xml", s);
    }
    zw.finish().unwrap().into_inner()
}

/// CSV via the push API; also asserts the pull API ([`CsvSession`]) yields identical bytes.
fn csv_of(xlsx: &[u8]) -> String {
    let mut out = Vec::new();
    export_sheet_csv(xlsx, SheetSelector::Index(0), &mut out).expect("export");
    let mut pulled = Vec::new();
    let mut session = CsvSession::open(xlsx.to_vec(), SheetSelector::Index(0)).expect("session");
    while let Some(chunk) = session.next_chunk().expect("chunk") {
        pulled.extend_from_slice(&chunk);
    }
    assert_eq!(out, pulled, "pull and push exports differ");
    String::from_utf8(out).expect("utf-8")
}

#[test]
fn golden_csv() {
    // Catches: CSV quoting, date-system, cached-formula, trailing-empty and merged-cell
    // semantics drifting from the documented contract in `csv_export`.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/csv");
    let mut cases: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            let n = e.unwrap().file_name().into_string().unwrap();
            n.strip_suffix(".sheet.xml").map(str::to_owned)
        })
        .collect();
    cases.sort();
    assert!(cases.len() >= 6, "golden cases missing: {cases:?}");
    for case in cases {
        let sheet = std::fs::read_to_string(dir.join(format!("{case}.sheet.xml"))).unwrap();
        let sst = std::fs::read_to_string(dir.join(format!("{case}.sst.xml"))).ok();
        let want = std::fs::read_to_string(dir.join(format!("{case}.csv"))).unwrap();
        let xlsx = build_xlsx(&sheet, sst.as_deref(), case.ends_with("_1904"));
        assert_eq!(csv_of(&xlsx), want, "golden mismatch for {case}");
    }
}

#[test]
fn streams_across_chunk_boundaries() {
    // Catches: a <row> or tag split across inflate chunks being dropped or double-parsed.
    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    let mut want = String::new();
    for r in 1..=40_000u32 {
        sheet.push_str(&format!(
            r#"<row r="{r}" spans="1:3"><c r="A{r}"><v>{r}</v></c><c r="C{r}" t="inlineStr"><is><t>x,{r}</t></is></c></row>"#
        ));
        want.push_str(&format!("{r},,\"x,{r}\"\r\n"));
    }
    sheet.push_str("</sheetData></worksheet>");
    let xlsx = build_xlsx(&sheet, None, false);
    let mut chunks = 0usize;
    struct Count<'a>(&'a mut usize, Vec<u8>);
    impl Write for Count<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            *self.0 += 1;
            self.1.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Count(&mut chunks, Vec::new());
    let stats = export_sheet_csv(&xlsx, SheetSelector::Name("Data"), &mut sink).unwrap();
    assert_eq!(String::from_utf8(sink.1).unwrap(), want);
    assert_eq!(stats.rows, 40_000);
    assert_eq!(csv_of(&xlsx), want);
    assert!(
        chunks > 4,
        "output must reach the sink in bounded chunks, got {chunks}"
    );
}

#[test]
fn errors_carry_codes_and_sink_failures_propagate() {
    // Catches: swallowed sink errors / a missing sheet silently producing empty CSV.
    let xlsx = build_xlsx(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
        None,
        false,
    );
    let mut out = Vec::new();
    let e = export_sheet_csv(&xlsx, SheetSelector::Name("Nope"), &mut out).unwrap_err();
    assert_eq!(e.code(), "sheet-not-found");
    let e = export_sheet_csv(&xlsx, SheetSelector::Index(3), &mut out).unwrap_err();
    assert_eq!(e.code(), "sheet-not-found");
    let e = export_sheet_csv(b"not a zip", SheetSelector::Index(0), &mut out).unwrap_err();
    assert_eq!(e.code(), "invalid-workbook");

    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let e = export_sheet_csv(&xlsx, SheetSelector::Index(0), &mut Broken).unwrap_err();
    assert!(matches!(e, CsvError::Io(_)), "{e}");
    assert_eq!(e.code(), "sink-error");
}

#[test]
fn rows_out_of_order_are_rejected() {
    // Catches: silently emitting a mis-ordered sheet (streaming needs ascending rows).
    let xlsx = build_xlsx(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="2"><c r="A2"><v>1</v></c></row><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#,
        None,
        false,
    );
    let e = export_sheet_csv(&xlsx, SheetSelector::Index(0), &mut Vec::new()).unwrap_err();
    assert_eq!(e.code(), "invalid-sheet-xml");
}

#[test]
fn truncated_sheet_data_is_an_error() {
    // Catches: a worksheet cut off before </sheetData> silently exporting only the rows seen.
    let xlsx = build_xlsx(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1</v></c></row>"#,
        None,
        false,
    );
    let e = export_sheet_csv(&xlsx, SheetSelector::Index(0), &mut Vec::new()).unwrap_err();
    assert_eq!(e.code(), "invalid-sheet-xml");
    let mut s = CsvSession::open(xlsx, SheetSelector::Index(0)).unwrap();
    let e = s.next_chunk().unwrap_err();
    assert_eq!(e.code(), "invalid-sheet-xml");
}

#[test]
fn pull_session_is_paced_by_the_caller() {
    // Catches: a pull API that inflates the whole sheet up front (no backpressure possible).
    let mut sheet = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for r in 1..=40_000u32 {
        sheet.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#));
    }
    sheet.push_str("</sheetData></worksheet>");
    let xlsx = build_xlsx(&sheet, None, false);
    let mut s = CsvSession::open(xlsx, SheetSelector::Index(0)).unwrap();
    let first = s.next_chunk().unwrap().unwrap();
    assert!(
        first.len() < 256 * 1024,
        "first chunk is {} bytes",
        first.len()
    );
    assert!(
        s.stats().rows < 40_000,
        "one pull must not process the whole sheet ({} rows)",
        s.stats().rows
    );
}
