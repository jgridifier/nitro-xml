// SPDX-License-Identifier: MIT
//! Hostile-file corpus (docs/security/hostile-files.md): every case is built in memory (nothing is
//! written to disk and no bomb is ever expanded) and must either open inside a time and heap
//! budget or be refused with a named error. One sequential test, so the heap counter is not
//! shared with other tests.
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Cursor, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let c = CUR.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(c, Ordering::Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Ordering::Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() {
            let c = CUR.fetch_add(n - l.size(), Ordering::Relaxed) + (n - l.size());
            PEAK.fetch_max(c, Ordering::Relaxed);
        } else {
            CUR.fetch_sub(l.size() - n, Ordering::Relaxed);
        }
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;

const X: &str = "fixtures/generated/xlsx/cells_1k.xlsx";
const P: &str = "fixtures/generated/pptx/painter_placeholder.pptx";

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Rewrite a fixture: `f(name, bytes)` returns replacement entries (empty = drop).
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

fn replace(path: &str, part: &str, new: Vec<u8>) -> Vec<u8> {
    rewrite(path, |n, b| {
        vec![(n.to_owned(), if n == part { new.clone() } else { b })]
    })
}

#[derive(Clone)]
struct Raw {
    name: String,
    data: Vec<u8>,
    method: u16,
    flags: u16,
    crc: u32,
    usize_: u32,
    lh_offset: Option<u32>,
}

impl Raw {
    fn stored(name: &str, data: &[u8]) -> Raw {
        Raw {
            name: name.to_owned(),
            crc: crc32fast::hash(data),
            usize_: data.len() as u32,
            data: data.to_vec(),
            method: 0,
            flags: 0,
            lh_offset: None,
        }
    }
}

fn build_raw(entries: &[Raw]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut offsets = Vec::new();
    for e in entries {
        offsets.push(out.len() as u32);
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&e.flags.to_le_bytes());
        out.extend_from_slice(&e.method.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0x21, 0]);
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&e.usize_.to_le_bytes());
        out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(e.name.as_bytes());
        out.extend_from_slice(&e.data);
    }
    let cd = out.len() as u32;
    for (e, off) in entries.iter().zip(&offsets) {
        out.extend_from_slice(&0x02014b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&e.flags.to_le_bytes());
        out.extend_from_slice(&e.method.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0x21, 0]);
        out.extend_from_slice(&e.crc.to_le_bytes());
        out.extend_from_slice(&(e.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&e.usize_.to_le_bytes());
        out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0; 12]);
        out.extend_from_slice(&e.lh_offset.unwrap_or(*off).to_le_bytes());
        out.extend_from_slice(e.name.as_bytes());
    }
    let cd_len = out.len() as u32 - cd;
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn raw_of(path: &str) -> Vec<Raw> {
    let mut ar = zip::ZipArchive::new(Cursor::new(fixture(path))).unwrap();
    (0..ar.len())
        .map(|i| {
            let mut e = ar.by_index(i).unwrap();
            let name = e.name().unwrap().into_owned();
            let mut b = Vec::new();
            e.read_to_end(&mut b).unwrap();
            Raw::stored(&name, &b)
        })
        .collect()
}

const SS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";

fn sheet(inner_before: &str, rows: &str, after: &str) -> Vec<u8> {
    format!("<?xml version=\"1.0\"?><worksheet {SS}>{inner_before}<sheetData>{rows}</sheetData>{after}</worksheet>").into_bytes()
}

fn zeros_part_zip(parts: usize, size: usize, names: impl Fn(usize) -> String) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let chunk = vec![b' '; 1 << 20];
    for i in 0..parts {
        out.start_file(names(i), opts).unwrap();
        let mut left = size;
        while left > 0 {
            let n = left.min(chunk.len());
            out.write_all(&chunk[..n]).unwrap();
            left -= n;
        }
    }
    out.finish().unwrap().into_inner()
}

use nitro_xml::opc::opc::limits;
use nitro_xml::opc::zip::ZipPackage;

fn viewer_kind(bytes: &[u8]) -> Option<&'static str> {
    ZipPackage::check_viewer_limits(bytes)
        .err()
        .map(|e| e.kind())
}

/// Run `f`, returning (elapsed ms, peak extra heap bytes).
fn measure<T>(f: impl FnOnce() -> T) -> (T, u128, usize) {
    let base = CUR.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let out = f();
    (
        out,
        t.elapsed().as_millis(),
        PEAK.load(Ordering::Relaxed).saturating_sub(base),
    )
}

fn xlsx_open(bytes: &[u8]) -> Result<nitro_xml::xlsx::WorkbookSlice, String> {
    nitro_xml::xlsx::load_workbook(bytes)
}

fn with_entry(path: &str, extra: Raw) -> Vec<u8> {
    let mut r = raw_of(path);
    r.push(extra);
    build_raw(&r)
}

#[test]
fn hostile_corpus() {
    limits::reset();

    // Zip bombs: ratio, declared total, entry count. Refused at open from the directory alone.
    let bomb = replace(X, "xl/worksheets/sheet1.xml", vec![b' '; 100 << 20]);
    assert_eq!(viewer_kind(&bomb), Some("compression_ratio"), "ratio bomb");
    let total = zeros_part_zip(33, 9_900_000, |i| format!("p{i}.xml"));
    assert_eq!(viewer_kind(&total), Some("total_too_large"), "total bomb");
    let many = zeros_part_zip(nitro_xml::opc::zip::MAX_PARTS + 1, 0, |i| {
        format!("p{i}.xml")
    });
    assert_eq!(viewer_kind(&many), Some("too_many_parts"), "entry count");

    // Zip tricks.
    let dup = with_entry(X, Raw::stored("xl/workbook.xml", b"<workbook/>"));
    assert_eq!(viewer_kind(&dup), Some("duplicate_part"), "duplicate name");
    let dup_case = with_entry(X, Raw::stored("XL/Workbook.xml", b"<workbook/>"));
    assert_eq!(
        viewer_kind(&dup_case),
        Some("duplicate_part"),
        "duplicate name, other case"
    );
    for name in [
        "../../evil.xml",
        "//etc/passwd",
        "..\\evil.xml",
        "a/../../b.xml",
        "C:/x.xml",
    ] {
        let b = with_entry(X, Raw::stored(name, b"<a/>"));
        assert_eq!(viewer_kind(&b), Some("unsafe_part_name"), "name {name}");
    }
    let mut enc = raw_of(X);
    for e in enc
        .iter_mut()
        .filter(|e| e.name == "xl/worksheets/sheet1.xml")
    {
        e.flags |= 1;
    }
    assert_eq!(
        viewer_kind(&build_raw(&enc)),
        Some("encrypted_entry"),
        "encrypted entry"
    );
    let mut alias = Raw::stored("xl/alias.xml", b"<a/>");
    alias.lh_offset = Some(0);
    assert_eq!(
        viewer_kind(&with_entry(X, alias)),
        Some("overlapping_entries"),
        "aliased bytes"
    );
    // A cut-off or lying directory is a named archive error, not a panic or a huge allocation.
    let mut huge_count = build_raw(&raw_of(X));
    let n = huge_count.len();
    huge_count[n - 14..n - 10].copy_from_slice(&[0xff; 4]);
    assert_eq!(
        viewer_kind(&huge_count),
        Some("invalid_archive"),
        "claimed 65535 entries"
    );
    let mut bad_cd = build_raw(&raw_of(X));
    let n = bad_cd.len();
    bad_cd[n - 6..n - 2].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
    assert_eq!(
        viewer_kind(&bad_cd),
        Some("invalid_archive"),
        "directory offset past the end"
    );

    // Windows generators write `xl\\worksheets\\sheet1.xml`; Office opens it, so it opens here and
    // saves back with `/` names. Genuinely unsafe names stay refused.
    let slashed = rewrite(X, |n, b| vec![(n.replace('/', "\\"), b)]);
    assert!(
        slashed.windows(3).any(|w| w == b"xl\\"),
        "fixture must carry backslash names"
    );
    assert_eq!(viewer_kind(&slashed), None, "backslash names are tolerated");
    assert!(
        xlsx_open(&slashed).is_ok(),
        "backslash-named package must open"
    );
    let mut writer = nitro_xml::opc::write::PackageWriter::open(&slashed).expect("writer");
    writer.replace(
        "xl/worksheets/sheet1.xml",
        sheet("", "<row r=\"1\"><c r=\"A1\"><v>7</v></c></row>", ""),
    );
    let saved = writer.finish().expect("save");
    let mut saved_zip = zip::ZipArchive::new(Cursor::new(saved.clone())).unwrap();
    let names: Vec<String> = (0..saved_zip.len())
        .map(|i| saved_zip.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.contains('\\')),
        "saved names must use /: {names:?}"
    );
    assert!(names.iter().any(|n| n == "xl/workbook.xml"), "{names:?}");
    assert!(xlsx_open(&saved).is_ok(), "the saved package must reopen");
    let both = with_entry(X, Raw::stored("xl\\workbook.xml", b"<workbook/>"));
    assert_eq!(
        viewer_kind(&both),
        Some("duplicate_part"),
        "backslash alias of an existing name"
    );

    // XML attacks: DTDs and entities are refused outright; depth is capped; huge attribute lists
    // stay linear.
    let laughs = b"<?xml version=\"1.0\"?><!DOCTYPE l [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;\">]><l>&b;&b;</l>".to_vec();
    let xxe = b"<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><x>&e;</x>".to_vec();
    for (label, xml) in [("billion laughs", laughs), ("xxe", xxe)] {
        let b = replace(X, "xl/workbook.xml", xml);
        let err = xlsx_open(&b).err().unwrap_or_default();
        assert!(err.starts_with("dtd"), "{label}: {err}");
    }
    let deep = format!(
        "<?xml version=\"1.0\"?>{}{}",
        "<a>".repeat(5000),
        "</a>".repeat(5000)
    );
    let err = xlsx_open(&replace(X, "xl/workbook.xml", deep.into_bytes()))
        .err()
        .unwrap_or_default();
    assert!(err.starts_with("depth"), "depth: {err}");
    let mut attrs = format!("<?xml version=\"1.0\"?><worksheet {SS}><sheetData><row r=\"1\" ");
    for i in 0..200_000 {
        attrs += &format!("a{i}=\"1\" ");
    }
    attrs += "/></sheetData></worksheet>";
    let b = replace(X, "xl/worksheets/sheet1.xml", attrs.into_bytes());
    let (r, ms, heap) = measure(|| xlsx_open(&b).map(|_| ()));
    assert!(
        r.is_ok() && ms < 20_000 && heap < 300_000_000,
        "attrs: {r:?} {ms}ms {heap}B"
    );

    // Giant dimensions. A used range of A1:XFD1048576 once reserved 17 GB and aborted.
    let dim = replace(
        X,
        "xl/worksheets/sheet1.xml",
        sheet(
            "<dimension ref=\"A1:XFD1048576\"/>",
            "<row r=\"1048576\"><c r=\"XFD1048576\"><v>1</v></c></row>",
            "",
        ),
    );
    let (r, ms, heap) = measure(|| xlsx_open(&dim).map(|_| ()));
    assert!(
        r.is_ok() && ms < 20_000 && heap < 100_000_000,
        "dimension: {r:?} {ms}ms {heap}B"
    );
    let cols = replace(
        X,
        "xl/worksheets/sheet1.xml",
        sheet(
            "<cols><col min=\"1\" max=\"16384\" width=\"1e9\" customWidth=\"1\"/></cols>",
            "<row r=\"1\" ht=\"1e9\" customHeight=\"1\"><c r=\"A1\"><v>1</v></c></row>",
            "",
        ),
    );
    let (r, ms, _) = measure(|| xlsx_open(&cols).map(|_| ()));
    assert!(r.is_ok() && ms < 20_000, "huge widths: {r:?} {ms}ms");

    // Conditional-format blocks past the limit load truncated and say so.
    let mut cf = String::new();
    for i in 1..=2_000u32 {
        cf += &format!("<conditionalFormatting sqref=\"A{i}\"><cfRule type=\"cellIs\" dxfId=\"0\" priority=\"{i}\" operator=\"greaterThan\"><formula>1</formula></cfRule></conditionalFormatting>");
    }
    let cfb = replace(
        X,
        "xl/worksheets/sheet1.xml",
        sheet("", "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>", &cf),
    );
    limits::set_from_json("{\"maxCfBlocks\":100}").expect("limits");
    limits::take_notes();
    xlsx_open(&cfb).expect("cf open");
    limits::reset();
    let notes = limits::take_notes();
    assert!(
        notes.iter().any(|n| n.code == "limit_truncated"
            && n.limit == 100
            && n.actual == 2_000
            && n.part.ends_with("sheet1.xml")),
        "cf truncation note missing or incomplete: {notes:?}"
    );
    assert!(
        limits::set_from_json("{\"maxPartz\":1}").is_err(),
        "typo'd limit must be an error"
    );

    // 100k-shape slides were quadratic (150 s). Time must scale linearly; the shape cap truncates.
    let slide = |n: u32| {
        let mut m = String::new();
        for i in 0..n {
            m += &format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{}\" name=\"s\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"100000\" cy=\"100000\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:sp>", i + 2, (i % 100) * 90000, (i / 100) * 9000);
        }
        let s = format!("<?xml version=\"1.0\"?><p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{m}</p:spTree></p:cSld></p:sld>");
        replace(P, "ppt/slides/slide1.xml", s.into_bytes())
    };
    let open_pptx = |b: &[u8]| {
        nitro_xml::pptx::Presentation::open(b)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    let (small, big) = (slide(3_000), slide(12_000));
    let (r1, t1, _) = measure(|| open_pptx(&small));
    let (r2, t2, _) = measure(|| open_pptx(&big));
    assert!(r1.is_ok() && r2.is_ok(), "{r1:?} {r2:?}");
    assert!(
        t2 < t1.max(20) * 12,
        "shape tree parse is superlinear: {t1}ms for 3k, {t2}ms for 12k"
    );
    limits::take_notes();
    limits::set_from_json("{\"maxShapesPerTree\":500}").expect("limits");
    assert!(open_pptx(&big).is_ok());
    limits::reset();
    assert!(
        limits::take_notes().iter().any(|n| n.limit == 500
            && n.actual > 500
            && n.message.contains("only the first 500 were loaded")),
        "shape truncation notice missing"
    );

    // Formula DoS. Whole-column and whole-grid sums in every row used to order dependencies
    // pairwise (44 s at 20k formulas); a shared range node makes that linear, under default limits.
    let mut rows = String::new();
    for i in 1..=5_000 {
        rows += &format!(
            "<row r=\"{i}\"><c r=\"A{i}\"><f>SUM(A:A)+SUM($A$1:$XFD$1048576)</f></c></row>"
        );
    }
    let storm = replace(X, "xl/worksheets/sheet1.xml", sheet("", &rows, ""));
    limits::take_notes();
    let (_, ms, _) = measure(|| {
        let mut e = nitro_xml::xlsx::formula::load_calc_engine(&storm).expect("engine");
        e.recalculate_all();
    });
    assert!(ms < 20_000, "whole-column storm took {ms}ms");
    assert!(
        limits::take_notes().is_empty(),
        "default limits must not stop this"
    );

    // The far-off safety net: every formula reading a different huge range is quadratic in edges.
    let mut rows = String::new();
    for i in 1..=3_000 {
        rows += &format!(
            "<row r=\"{i}\"><c r=\"A{i}\"><f>1+0</f></c><c r=\"B{i}\"><f>SUM(A$1:A{i})</f></c></row>"
        );
    }
    let ladder = replace(X, "xl/worksheets/sheet1.xml", sheet("", &rows, ""));
    limits::set_from_json("{\"maxCalcWork\":200000}").expect("limits");
    let (_, ms, _) = measure(|| {
        let mut e = nitro_xml::xlsx::formula::load_calc_engine(&ladder).expect("engine");
        e.recalculate_all();
    });
    limits::reset();
    assert!(ms < 20_000, "bounded recalculation took {ms}ms");
    assert!(
        limits::take_notes()
            .iter()
            .any(|n| n.part == "recalculation" && n.limit == 200_000 && n.actual > 200_000),
        "recalc budget note missing"
    );
}
