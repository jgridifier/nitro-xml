// SPDX-License-Identifier: MIT
//! Central-directory audit: the tricks a hostile zip plays with names, entry ranges and flags.
//!
//! The `zip` crate silently keeps the last of two same-named entries and happily opens entries
//! that overlap, so the policy is enforced here over the raw directory records:
//! - duplicate names (exact, or equal ignoring case) are refused: which copy a reader sees would
//!   differ between tools, the classic way to smuggle content past a scanner;
//! - names are normalised first: some Windows generators write `xl\worksheets\sheet1.xml`, which
//!   Office opens, so `\` reads and saves as `/`;
//! - names that could escape a directory (`..` segments, `//`, absolute paths, drive letters,
//!   control characters) are refused, so a saved package can never carry a zip-slip name;
//! - entries flagged encrypted (traditional, strong, or AES method 99) are refused by name;
//! - entries whose stored bytes overlap are refused (one compressed stream aliased under many
//!   names multiplies the inflated size without growing the file).

use std::collections::HashSet;

use super::range::{le16, le32};
use super::ZipError;

/// One central-directory record, reduced to what the audit needs.
struct Record {
    name: String,
    flags: u16,
    method: u16,
    compressed: u32,
    offset: u32,
}

const CD_SIGNATURE: u32 = 0x0201_4b50;
const CD_FIXED: usize = 46;
/// Local header fixed part: the smallest a stored entry's header can be.
const LOCAL_FIXED: u64 = 30;
/// Never walk more records than a hostile count could justify; the part limit is checked later.
const MAX_RECORDS: usize = 1 << 20;

/// Read-at access to the archive bytes (memory or a range source).
pub(super) trait CdSource {
    fn fetch(&self, off: u64, len: usize) -> Result<Vec<u8>, ZipError>;
    fn total(&self) -> u64;
}

impl CdSource for &[u8] {
    fn fetch(&self, off: u64, len: usize) -> Result<Vec<u8>, ZipError> {
        let start = usize::try_from(off).map_err(|_| ZipError::CdTruncated)?;
        let end = start.saturating_add(len).min(self.len());
        self.get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or(ZipError::CdTruncated)
    }
    fn total(&self) -> u64 {
        self.len() as u64
    }
}

impl CdSource for &dyn super::RangeSource {
    fn fetch(&self, off: u64, len: usize) -> Result<Vec<u8>, ZipError> {
        let total = self.len()?;
        let len = (len as u64).min(total.saturating_sub(off)) as u32;
        self.read_at(off, len)
    }
    fn total(&self) -> u64 {
        self.len().unwrap_or(0)
    }
}

/// The name a part is known by: backslashes become `/` and the one leading `/` Office tolerates
/// is dropped. Reader, auditor and writer all use this, so a backslash-named part is found and
/// saved under its `/` name.
pub fn normalize_zip_name(raw: &str) -> String {
    let slashed = raw.replace('\\', "/");
    slashed.strip_prefix('/').unwrap_or(&slashed).to_owned()
}

/// Whether a (normalised) part name could escape a directory when a tool extracts the package.
pub fn unsafe_name_reason(name: &str) -> Option<&'static str> {
    if name.starts_with('/') {
        return Some("is an absolute path");
    }
    if name.contains("//") {
        return Some("contains an empty path segment (`//`)");
    }
    if name.chars().any(|c| c.is_control()) {
        return Some("contains a control character");
    }
    let mut bytes = name.bytes();
    if let (Some(a), Some(b':')) = (bytes.next(), bytes.next()) {
        if a.is_ascii_alphabetic() {
            return Some("starts with a drive letter");
        }
    }
    if name.split('/').any(|segment| segment == "..") {
        return Some("contains a `..` segment");
    }
    None
}

/// Walk the directory from `cd_start` and apply the policy above. `name_of` strips the one leading
/// `/` that Office tolerates, matching the names the reader exposes.
pub(super) fn audit(source: impl CdSource, cd_start: u64) -> Result<(), ZipError> {
    let mut records: Vec<Record> = Vec::new();
    let mut at = cd_start;
    let total = source.total();
    let mut window: Vec<u8> = Vec::new();
    let mut window_at = 0u64;
    // `need` bytes at `at` are in view, fetching a fresh 256 KiB window when they are not.
    fn ensure(
        source: &impl CdSource,
        window: &mut Vec<u8>,
        window_at: &mut u64,
        at: u64,
        need: usize,
    ) -> Result<(), ZipError> {
        let covered = at >= *window_at && at - *window_at + need as u64 <= window.len() as u64;
        if !covered {
            *window = source.fetch(at, need.max(256 * 1024))?;
            *window_at = at;
        }
        Ok(())
    }
    while at < total {
        if records.len() >= MAX_RECORDS {
            return Err(ZipError::CdTruncated);
        }
        ensure(&source, &mut window, &mut window_at, at, CD_FIXED)?;
        let base = (at - window_at) as usize;
        let Some(head) = window.get(base..base + CD_FIXED) else {
            break;
        };
        if le32(head, 0) != CD_SIGNATURE {
            break;
        }
        let name_len = usize::from(le16(head, 28));
        let record_len =
            CD_FIXED + name_len + usize::from(le16(head, 30)) + usize::from(le16(head, 32));
        ensure(&source, &mut window, &mut window_at, at, record_len)?;
        let base = (at - window_at) as usize;
        let head = window
            .get(base..base + CD_FIXED)
            .ok_or(ZipError::CdTruncated)?;
        let name_bytes = window
            .get(base + CD_FIXED..base + CD_FIXED + name_len)
            .ok_or(ZipError::CdTruncated)?;
        records.push(Record {
            name: String::from_utf8_lossy(name_bytes).into_owned(),
            flags: le16(head, 8),
            method: le16(head, 10),
            compressed: le32(head, 20),
            offset: le32(head, 42),
        });
        at += record_len as u64;
    }

    let mut exact: HashSet<String> = HashSet::with_capacity(records.len());
    let mut lower: HashSet<String> = HashSet::with_capacity(records.len());
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for r in &records {
        if r.name.ends_with('/') || r.name.ends_with('\\') {
            continue;
        }
        if let Some(reason) = unsafe_name_reason(&normalize_zip_name(&r.name)) {
            return Err(ZipError::UnsafePartName {
                name: r.name.clone(),
                reason,
            });
        }
        if r.flags & 0x0041 != 0 || r.method == 99 {
            return Err(ZipError::EncryptedEntry {
                name: r.name.clone(),
            });
        }
        let normal = normalize_zip_name(&r.name);
        if !lower.insert(normal.to_lowercase()) || !exact.insert(normal.clone()) {
            return Err(ZipError::DuplicatePart { name: normal });
        }
        // ZIP64 placeholders carry the real value in an extra field; skip those for the range test.
        if r.offset != 0xFFFF_FFFF && r.compressed != 0xFFFF_FFFF {
            let start = u64::from(r.offset);
            let min_end = start + LOCAL_FIXED + r.name.len() as u64 + u64::from(r.compressed);
            ranges.push((start, min_end));
        }
    }
    ranges.sort_unstable();
    if let Some(pair) = ranges.windows(2).find(|w| w[0].1 > w[1].0) {
        let culprit = records
            .iter()
            .find(|r| u64::from(r.offset) == pair[1].0)
            .map_or_else(String::new, |r| r.name.clone());
        return Err(ZipError::OverlappingEntries { name: culprit });
    }
    Ok(())
}
