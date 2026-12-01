// SPDX-License-Identifier: MIT
//! Random-access open (#732): the package opens through a `RangeSource` and fetches parts by offset.

use std::cell::Cell;

use nitro_xml_opc::zip::{Bytes, RangeSource, ZipError, ZipLimits, ZipPackage};

const SAMPLE: &[u8] = include_bytes!("../../../../demo/samples/sample.xlsx");

struct Counting<'a> {
    data: &'a [u8],
    bytes_read: Cell<u64>,
}

impl<'a> Counting<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            bytes_read: Cell::new(0),
        }
    }
}

impl RangeSource for Counting<'_> {
    fn len(&self) -> Result<u64, ZipError> {
        Ok(self.data.len() as u64)
    }
    fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError> {
        let start = usize::try_from(off).unwrap();
        let end = start.saturating_add(len as usize).min(self.data.len());
        let out = self.data.get(start..end).unwrap_or_default().to_vec();
        self.bytes_read
            .set(self.bytes_read.get() + out.len() as u64);
        Ok(out)
    }
}

#[test]
fn range_open_lists_same_parts_and_reads_little_before_first_part() {
    let mut memory = ZipPackage::open(SAMPLE).unwrap();
    let expected: Vec<String> = memory.part_names().map(str::to_owned).collect();

    let source = Counting::new(SAMPLE);
    let mut ranged = ZipPackage::open_range(&source, ZipLimits::default()).unwrap();
    let names: Vec<String> = ranged.part_names().map(str::to_owned).collect();
    assert_eq!(names, expected);

    let workbook = ranged.read("xl/workbook.xml").unwrap().unwrap();
    assert_eq!(workbook, memory.read("xl/workbook.xml").unwrap().unwrap());
    assert!(
        source.bytes_read.get() < 64 * 1024 + workbook.len() as u64,
        "read {} bytes before workbook.xml",
        source.bytes_read.get()
    );
}

fn c(b: &mut Vec<u8>, v: &[u8]) {
    b.extend_from_slice(v);
}

/// One stored entry, built by hand. `descriptor`: sizes/CRC zero in the local header, trailing data
/// descriptor. `zip64`: ZIP64 EOCD record + locator, EOCD fields saturated.
fn build_zip(name: &str, data: &[u8], descriptor: bool, zip64: bool) -> Vec<u8> {
    let crc = crc32fast::hash(data);
    let n = data.len() as u32;
    let flags: u16 = if descriptor { 8 } else { 0 };
    let mut out = Vec::new();
    c(&mut out, &0x0403_4b50u32.to_le_bytes());
    c(&mut out, &20u16.to_le_bytes());
    c(&mut out, &flags.to_le_bytes());
    c(&mut out, &[0; 6]); // method stored, time, date
    if descriptor {
        c(&mut out, &[0; 12]);
    } else {
        c(&mut out, &crc.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
    }
    c(&mut out, &(name.len() as u16).to_le_bytes());
    c(&mut out, &[0; 2]);
    c(&mut out, name.as_bytes());
    c(&mut out, data);
    if descriptor {
        c(&mut out, &0x0807_4b50u32.to_le_bytes());
        c(&mut out, &crc.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
    }
    let cd_off = out.len() as u64;
    let mut cd = Vec::new();
    c(&mut cd, &0x0201_4b50u32.to_le_bytes());
    c(&mut cd, &20u16.to_le_bytes());
    c(&mut cd, &20u16.to_le_bytes());
    c(&mut cd, &flags.to_le_bytes());
    c(&mut cd, &[0; 6]);
    c(&mut cd, &crc.to_le_bytes());
    c(&mut cd, &n.to_le_bytes());
    c(&mut cd, &n.to_le_bytes());
    c(&mut cd, &(name.len() as u16).to_le_bytes());
    c(&mut cd, &[0; 12]); // extra, comment, disk, attrs
    c(&mut cd, &0u32.to_le_bytes()); // local header offset
    c(&mut cd, name.as_bytes());
    let cd_size = cd.len() as u64;
    c(&mut out, &cd);
    if zip64 {
        let rec_at = out.len() as u64;
        c(&mut out, &0x0606_4b50u32.to_le_bytes());
        c(&mut out, &44u64.to_le_bytes());
        c(&mut out, &[45, 0, 45, 0]);
        c(&mut out, &[0; 8]); // disk numbers
        c(&mut out, &1u64.to_le_bytes());
        c(&mut out, &1u64.to_le_bytes());
        c(&mut out, &cd_size.to_le_bytes());
        c(&mut out, &cd_off.to_le_bytes());
        c(&mut out, &0x0706_4b50u32.to_le_bytes());
        c(&mut out, &0u32.to_le_bytes());
        c(&mut out, &rec_at.to_le_bytes());
        c(&mut out, &1u32.to_le_bytes());
    }
    c(&mut out, &0x0605_4b50u32.to_le_bytes());
    c(&mut out, &[0; 4]);
    if zip64 {
        c(&mut out, &[0xff; 2]);
        c(&mut out, &[0xff; 2]);
        c(&mut out, &[0xff; 4]);
        c(&mut out, &[0xff; 4]);
    } else {
        c(&mut out, &1u16.to_le_bytes());
        c(&mut out, &1u16.to_le_bytes());
        c(&mut out, &(cd_size as u32).to_le_bytes());
        c(&mut out, &(cd_off as u32).to_le_bytes());
    }
    c(&mut out, &[0; 2]);
    out
}

fn open(bytes: &Vec<u8>) -> Result<ZipPackage<'_>, ZipError> {
    ZipPackage::open_range(bytes, ZipLimits::default())
}

#[test]
fn zip64_eocd_opens() {
    let bytes = build_zip("a.txt", b"hello zip64", false, true);
    let mut pkg = open(&bytes).unwrap();
    assert_eq!(pkg.read("a.txt").unwrap().unwrap(), b"hello zip64");
}

#[test]
fn data_descriptor_entry_opens() {
    let bytes = build_zip("a.txt", b"hello descriptor", true, false);
    let mut pkg = open(&bytes).unwrap();
    assert_eq!(pkg.read("a.txt").unwrap().unwrap(), b"hello descriptor");
    let bytes = build_zip("a.txt", b"both", true, true);
    assert_eq!(
        open(&bytes).unwrap().read("a.txt").unwrap().unwrap(),
        b"both"
    );
}

#[test]
fn missing_eocd_is_typed() {
    for bytes in [vec![], vec![0u8; 10], vec![7u8; 5000]] {
        assert_eq!(open(&bytes).err().unwrap().kind(), "zip_eocd_missing");
    }
    let zip = build_zip("a.txt", b"x", false, false);
    let cut = zip[..zip.len() - 3].to_vec();
    assert_eq!(open(&cut).err().unwrap().kind(), "zip_eocd_missing");
}

#[test]
fn truncated_directory_is_typed() {
    // Directory offset points past the EOCD.
    let mut zip = build_zip("a.txt", b"x", false, false);
    let at = zip.len() - 6;
    zip[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(open(&zip).err().unwrap().kind(), "zip_cd_truncated");
    // Entry count larger than the directory can hold.
    let mut zip = build_zip("a.txt", b"x", false, false);
    let at = zip.len() - 12;
    zip[at..at + 2].copy_from_slice(&50u16.to_le_bytes());
    assert_eq!(open(&zip).err().unwrap().kind(), "zip_cd_truncated");
    // ZIP64 locator pointing at nothing.
    let mut zip = build_zip("a.txt", b"x", false, true);
    let rec = zip.len() - 22 - 20 - 56;
    zip[rec..rec + 4].copy_from_slice(&[0; 4]);
    assert_eq!(open(&zip).err().unwrap().kind(), "zip_cd_truncated");
}

#[test]
fn corrupted_bytes_never_panic() {
    let zip = build_zip("a.txt", b"payload", false, false);
    for i in 0..zip.len() {
        let mut m = zip.clone();
        m[i] ^= 0xff;
        if let Ok(mut pkg) = open(&m) {
            let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
            for n in names {
                let _ = pkg.read(&n);
            }
        }
    }
}

#[test]
fn limits_are_enforced_on_the_range_path() {
    let zip = build_zip("a.txt", &[b'x'; 4096], false, false);
    let kind = |limits| ZipPackage::open_range(&zip, limits).err().map(|e| e.kind());
    let base = ZipLimits::default();
    assert_eq!(
        kind(ZipLimits {
            max_part_bytes: 100,
            ..base
        }),
        Some("part_too_large")
    );
    assert_eq!(
        kind(ZipLimits {
            max_parts: 0,
            ..base
        }),
        Some("too_many_parts")
    );
    assert_eq!(
        kind(ZipLimits {
            max_input_bytes: 10,
            ..base
        }),
        Some("input_too_large")
    );
    assert_eq!(
        kind(ZipLimits {
            max_total_bytes: 100,
            ..base
        }),
        Some("total_too_large")
    );
}

#[test]
fn compression_ratio_is_enforced_on_the_range_path() {
    let bomb =
        include_bytes!("../../../../fixtures/fuzz/zip/docx-document-over-25mib.zip").to_vec();
    let limits = ZipLimits {
        max_part_bytes: u64::MAX,
        max_total_bytes: u64::MAX,
        max_compression_ratio: 10,
        min_ratio_check_bytes: 0,
        ..ZipLimits::default()
    };
    assert_eq!(
        ZipPackage::open_range(&bomb, limits).err().unwrap().kind(),
        "compression_ratio"
    );
}

#[test]
fn large_package_reads_only_what_the_part_needs() {
    // 200 stored parts of 16 KiB: opening and reading one part must not touch the rest.
    let parts: Vec<(String, Vec<u8>)> = (0..200)
        .map(|i| (format!("p{i}.bin"), vec![(i % 251) as u8; 16 * 1024]))
        .collect();
    let zip = build_many(&parts);
    let source = Counting::new(&zip);
    let mut pkg = ZipPackage::open_range(&source, ZipLimits::default()).unwrap();
    assert_eq!(pkg.len(), 200);
    let part = pkg.read("p100.bin").unwrap().unwrap();
    assert_eq!(part, parts[100].1);
    assert!(
        source.bytes_read.get() < 64 * 1024 + part.len() as u64,
        "read {} of {} bytes",
        source.bytes_read.get(),
        zip.len()
    );
}

fn build_many(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data) in parts {
        let off = out.len() as u32;
        let crc = crc32fast::hash(data);
        let n = data.len() as u32;
        c(&mut out, &0x0403_4b50u32.to_le_bytes());
        c(&mut out, &20u16.to_le_bytes());
        c(&mut out, &[0; 8]);
        c(&mut out, &crc.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
        c(&mut out, &n.to_le_bytes());
        c(&mut out, &(name.len() as u16).to_le_bytes());
        c(&mut out, &[0; 2]);
        c(&mut out, name.as_bytes());
        c(&mut out, data);
        c(&mut cd, &0x0201_4b50u32.to_le_bytes());
        c(&mut cd, &20u16.to_le_bytes());
        c(&mut cd, &20u16.to_le_bytes());
        c(&mut cd, &[0; 8]);
        c(&mut cd, &crc.to_le_bytes());
        c(&mut cd, &n.to_le_bytes());
        c(&mut cd, &n.to_le_bytes());
        c(&mut cd, &(name.len() as u16).to_le_bytes());
        c(&mut cd, &[0; 12]);
        c(&mut cd, &off.to_le_bytes());
        c(&mut cd, name.as_bytes());
    }
    let cd_off = out.len() as u32;
    let cd_size = cd.len() as u32;
    c(&mut out, &cd);
    c(&mut out, &0x0605_4b50u32.to_le_bytes());
    c(&mut out, &[0; 4]);
    c(&mut out, &(parts.len() as u16).to_le_bytes());
    c(&mut out, &(parts.len() as u16).to_le_bytes());
    c(&mut out, &cd_size.to_le_bytes());
    c(&mut out, &cd_off.to_le_bytes());
    c(&mut out, &[0; 2]);
    out
}

#[test]
fn prepended_bytes_before_the_zip_are_tolerated() {
    let mut bytes = vec![b'J'; 1000];
    bytes.extend(build_zip("a.txt", b"shifted", false, false));
    assert_eq!(
        open(&bytes).unwrap().read("a.txt").unwrap().unwrap(),
        b"shifted"
    );
}
