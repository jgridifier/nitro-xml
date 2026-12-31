// SPDX-License-Identifier: MIT
//! What editing and saving a large sheet need in memory, on top of the open workbook.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use nitro_xml_opc::write::new_package;
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::editor::EditorSession;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        System.dealloc(at, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

/// `rows` rows of nine numbers and their sum, with a page setup after them. Also the size of the sheet's text.
fn workbook(rows: u32) -> (Vec<u8>, usize) {
    let mut sheet = format!("<worksheet xmlns=\"{NS}\"><sheetData>");
    for r in 1..=rows {
        write!(sheet, "<row r=\"{r}\">").unwrap();
        for (i, col) in ('A'..='I').enumerate() {
            let n = (u64::from(r) * 7919 + i as u64 * 104_729) % 1_000_003;
            write!(sheet, "<c r=\"{col}{r}\"><v>{n}.25</v></c>").unwrap();
        }
        write!(
            sheet,
            "<c r=\"J{r}\"><f>SUM(A{r}:I{r})</f><v>0</v></c></row>"
        )
        .unwrap();
    }
    sheet.push_str("</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>");
    let size = sheet.len();
    let part = |text: String| text.into_bytes();
    let parts = [
        ("[Content_Types].xml", part(format!("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{TYPES}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{TYPES}.worksheet+xml\"/></Types>"))),
        ("_rels/.rels", part(format!("<Relationships xmlns=\"{PKG_RELS}\"><Relationship Id=\"rId1\" Type=\"{RELS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"))),
        ("xl/workbook.xml", part(format!("<workbook xmlns=\"{NS}\" xmlns:r=\"{RELS}\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"))),
        ("xl/_rels/workbook.xml.rels", part(format!("<Relationships xmlns=\"{PKG_RELS}\"><Relationship Id=\"rId1\" Type=\"{RELS}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"))),
        ("xl/worksheets/sheet1.xml", part(sheet)),
    ];
    (new_package(&parts).expect("package"), size)
}

#[test]
fn editing_and_saving_a_large_sheet_take_little_more_memory() {
    // Catches: a save that keeps a large sheet's XML in memory (its source, its new text or a copy of either). On
    // 2 million cells that was 950 MB on top of the workbook, and a browser tab never gives such memory back.
    let (bytes, text) = workbook(20_000);
    let mut session = EditorSession::open(&bytes).expect("open");
    let opened = LIVE.load(Relaxed);
    let cell = serde_json::json!({"sheet": 0, "row": 40, "col": 2, "text": "12.5"});
    session.apply_raw("setCellInput", cell).expect("edit");
    let before = LIVE.load(Relaxed);
    // Catches: the calculation engine keeping an allocation or a hash entry for every cell a formula reads, as it did.
    // One cell in ten is a formula here, and each reads nine cells.
    let engine = (before - opened) / 200_000;
    assert!(engine < 160, "the engine takes {engine} bytes per cell");
    PEAK.store(before, Relaxed);
    let saved = session.save_settled(&bytes).expect("save");
    let grew = PEAK.load(Relaxed) - before;
    // The compressed sheet twice (alone, then in the package) and buffers.
    assert!(
        grew < text / 2 && grew < 2 * saved.len() + (3 << 19),
        "a save of {text} bytes of sheet text took {grew} bytes; the file is {} bytes",
        saved.len()
    );

    let mut package = ZipPackage::open(&saved).expect("saved package");
    let sheet = package.read("xl/worksheets/sheet1.xml").unwrap().unwrap();
    let sheet = String::from_utf8(sheet).unwrap();
    assert!(sheet.contains("<c r=\"C41\"><v>12.5</v></c>"));
    assert!(sheet.contains("<f>SUM(A20000:I20000)</f>"));
    assert!(sheet.ends_with("footer=\"0.3\"/></worksheet>"));
}
