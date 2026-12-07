// SPDX-License-Identifier: MIT
//! Repair on open: corrupt packages are built in memory from small fixtures; each must open, say
//! what was repaired, and after the repair pass reopen with no notes.
use std::io::{Cursor, Read, Write};

use nitro_xml::opc::opc::repair::{self, What};

const X: &str = "fixtures/generated/xlsx/cells_1k.xlsx";

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Rewrite a fixture: `f(name, bytes)` returns the replacement entries (empty = drop the part).
fn rewrite(path: &str, f: impl Fn(&str, Vec<u8>) -> Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut ar = zip::ZipArchive::new(Cursor::new(fixture(path))).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..ar.len() {
        let mut e = ar.by_index(i).unwrap();
        let name = e.name().unwrap().into_owned();
        let mut b = Vec::new();
        e.read_to_end(&mut b).unwrap();
        for (n, b) in f(&name, b) {
            out.start_file(n, opts).unwrap();
            out.write_all(&b).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

fn edit_part(path: &str, part: &str, edit: impl Fn(String) -> String) -> Vec<u8> {
    rewrite(path, |n, b| {
        let b = if n == part {
            let before = String::from_utf8(b.clone()).unwrap();
            let after = edit(before.clone());
            assert_ne!(before, after, "the edit of {part} changed nothing");
            after.into_bytes()
        } else {
            b
        };
        vec![(n.to_owned(), b)]
    })
}

fn remove_part(path: &str, part: &str) -> Vec<u8> {
    rewrite(path, |n, b| {
        if n == part {
            vec![]
        } else {
            vec![(n.to_owned(), b)]
        }
    })
}

fn names(notes: &[repair::RepairNote]) -> String {
    notes
        .iter()
        .map(|n| format!("{} {} {}", n.part, n.what.as_str(), n.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

const XI: &str = "fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx";
const D: &str = "fixtures/generated/docx/review_kinds.docx";
const DI: &str = "fixtures/real/docx/python-docx-having-images.docx";
const P: &str = "fixtures/generated/pptx/painter_placeholder.pptx";
const PI: &str = "fixtures/upstream/pptx/7cc22f8e5927_accessibility-images.pptx";

/// Open, return how many content units were read (cells, blocks or slide elements), then the
/// notes the open recorded.
type Opener = fn(&[u8]) -> Result<usize, String>;

fn xlsx_sheet(bytes: &[u8], sheet: usize) -> Result<usize, String> {
    let rect = nitro_xml::xlsx::ViewportRect {
        r0: 0,
        c0: 0,
        r1: 60,
        c1: 20,
    };
    let mut view = nitro_xml::xlsx::open_first_view(bytes, rect)?;
    view.ensure_sheet(sheet, rect)?;
    let ws = view.sheet(sheet).ok_or("sheet not loaded")?;
    Ok(ws.cells.len() + ws.drawings.len())
}
fn xlsx0(bytes: &[u8]) -> Result<usize, String> {
    xlsx_sheet(bytes, 0)
}
fn xlsx1(bytes: &[u8]) -> Result<usize, String> {
    xlsx_sheet(bytes, 1)
}
fn docx(bytes: &[u8]) -> Result<usize, String> {
    let s = nitro_xml::docx::PrintSession::open(bytes)?;
    Ok(s.model.blocks.len())
}
fn pptx(bytes: &[u8]) -> Result<usize, String> {
    let mut p = nitro_xml::pptx::Presentation::open(bytes).map_err(|e| e.to_string())?;
    p.ensure_all_slides().map_err(|e| e.to_string())?;
    let n = p.slide_count();
    let slide = p.slide(0).map_err(|e| e.to_string())?;
    let json = format!("{:?}", slide.elements.len());
    Ok(n * 1000 + json.parse::<usize>().unwrap_or(0))
}

/// The file opens, says what was repaired, and after the repair pass reopens with no notes.
fn repaired(open: Opener, bytes: &[u8], part: &str, what: What) -> usize {
    repair::take_notes();
    let first = open(bytes).unwrap_or_else(|e| panic!("a repairable file must open: {e}"));
    let notes = repair::take_notes();
    assert!(
        notes
            .iter()
            .any(|n| n.part.contains(part) && n.what == what),
        "want a {what:?} note for {part}, got:\n{}",
        names(&notes)
    );
    let fixed = repair::repair_package(bytes)
        .unwrap_or_else(|e| panic!("repair failed: {e}"))
        .expect("the damaged package must be rewritten");
    repair::take_notes();
    let again = open(&fixed).unwrap_or_else(|e| panic!("the repaired file must open: {e}"));
    let left = repair::take_notes();
    assert!(
        left.is_empty(),
        "repaired file still needs repair:\n{}",
        names(&left)
    );
    assert!(
        repair::repair_package(&fixed).unwrap().is_none(),
        "repairing a repaired file must change nothing"
    );
    let _ = first;
    again
}

#[test]
fn xlsx_repairs() {
    let clean = xlsx0(&fixture(X)).unwrap();
    assert!(
        repair::take_notes().is_empty(),
        "a clean file needs no repair"
    );

    // A sheet cut off mid-row keeps the rows before the cut.
    let cut = edit_part(X, "xl/worksheets/sheet1.xml", |s| {
        s[..s.len() * 2 / 3].to_owned()
    });
    let kept = repaired(xlsx0, &cut, "sheet1.xml", What::Truncated);
    assert!(kept > 0 && kept < clean, "kept {kept} of {clean} cells");

    // A part that is not XML at all cannot keep a prefix: the sheet is empty and says so.
    let garbled = edit_part(X, "xl/worksheets/sheet1.xml", |_| "\u{1}not xml".to_owned());
    repaired(xlsx0, &garbled, "sheet1.xml", What::Defaulted);

    // A DTD in a worksheet is refused by the parser; the sheet is dropped with a note.
    let dtd = edit_part(X, "xl/worksheets/sheet1.xml", |s| {
        s.replacen(
            "<worksheet",
            "<!DOCTYPE worksheet [<!ENTITY a \"b\">]><worksheet",
            1,
        )
    });
    repaired(xlsx0, &dtd, "sheet1.xml", What::Defaulted);

    // The styles part is gone but the workbook still points at it.
    let no_styles = remove_part(X, "xl/styles.xml");
    assert_eq!(
        repaired(xlsx0, &no_styles, "xl/workbook.xml", What::Dropped),
        clean
    );

    // A relationship that points nowhere.
    let bad_rel = edit_part(X, "xl/_rels/workbook.xml.rels", |s| {
        s.replace("sharedStrings.xml", "gone/sharedStrings.xml")
    });
    repaired(xlsx0, &bad_rel, "xl/workbook.xml", What::Dropped);

    // An invalid enumerated attribute.
    let bad_enum = edit_part(X, "xl/worksheets/sheet1.xml", |s| {
        s.replacen("<c r=\"B1\"", "<c r=\"B1\" t=\"bogus\"", 1)
    });
    assert_eq!(
        repaired(xlsx0, &bad_enum, "sheet1.xml", What::Defaulted),
        clean
    );

    // A picture whose bytes are gone (it is on the second sheet).
    let want = xlsx1(&fixture(XI)).unwrap();
    assert!(repair::take_notes().is_empty());
    let no_image = remove_part(XI, "xl/media/image1.png");
    let got = repaired(xlsx1, &no_image, "drawing1.xml", What::Dropped);
    assert!(got <= want, "{got} vs {want}");
}

#[test]
fn docx_repairs() {
    let clean = docx(&fixture(D)).unwrap();
    assert!(
        repair::take_notes().is_empty(),
        "a clean file needs no repair"
    );

    // The main part is cut off: Office recovers the readable beginning, so do we.
    let cut = edit_part(D, "word/document.xml", |s| {
        let at = s.find("</w:p>").map_or(s.len() / 2, |i| i + 6);
        s[..at + 20].to_owned()
    });
    let kept = repaired(docx, &cut, "word/document.xml", What::Truncated);
    assert!(kept >= 1);

    // The main part is not XML at all: nothing to recover, so the file is refused by name.
    let broken = edit_part(D, "word/document.xml", |_| "\u{1}not xml".to_owned());
    repair::take_notes();
    let err = docx(&broken).expect_err("a document with no readable body is refused");
    assert!(err.contains("word/document.xml"), "{err}");
    assert!(matches!(
        repair::repair_package(&broken),
        Err(repair::RepairError::MainPartUnreadable(_)) | Ok(_)
    ));
    repair::take_notes();

    let no_styles = remove_part(D, "word/styles.xml");
    repaired(docx, &no_styles, "word/document.xml", What::Dropped);

    let bad_rel = edit_part(D, "word/_rels/document.xml.rels", |s| {
        s.replace("styles.xml", "nowhere/styles.xml")
    });
    repaired(docx, &bad_rel, "document.xml", What::Dropped);

    let bad_enum = edit_part(D, "word/document.xml", |s| {
        s.replacen("<w:pPr>", "<w:pPr><w:jc w:val=\"bogus\"/>", 1)
    });
    assert_eq!(
        repaired(docx, &bad_enum, "word/document.xml", What::Defaulted),
        clean
    );

    let no_image = remove_part(DI, "word/media/image1.png");
    repaired(docx, &no_image, "word/", What::Dropped);
}

#[test]
fn pptx_repairs() {
    let clean = pptx(&fixture(P)).unwrap();
    assert!(
        repair::take_notes().is_empty(),
        "a clean file needs no repair"
    );

    let cut = edit_part(P, "ppt/slides/slide1.xml", |s| {
        s[..s.len() * 2 / 3].to_owned()
    });
    repaired(pptx, &cut, "slide1.xml", What::Truncated);

    let garbled = edit_part(P, "ppt/slides/slide1.xml", |_| "\u{1}not xml".to_owned());
    repaired(pptx, &garbled, "slide1.xml", What::Dropped);

    let no_theme = remove_part(P, "ppt/theme/theme1.xml");
    repaired(pptx, &no_theme, "slideMaster1.xml", What::Dropped);

    let bad_rel = edit_part(P, "ppt/slides/_rels/slide1.xml.rels", |s| {
        s.replace(
            "../slideLayouts/slideLayout1.xml",
            "../slideLayouts/gone.xml",
        )
    });
    repaired(pptx, &bad_rel, "slide1.xml", What::Dropped);

    let bad_enum = edit_part(P, "ppt/slides/slide1.xml", |s| {
        s.replacen("<a:p/>", "<a:p><a:pPr algn=\"bogus\"/></a:p>", 1)
    });
    repaired(pptx, &bad_enum, "slide1.xml", What::Defaulted);

    let no_image = remove_part(PI, "ppt/media/image1.png");
    repaired(pptx, &no_image, "slide1.xml", What::Dropped);
    let _ = clean;
}
