// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/package.ts (readZipParts, SourceIndex limits); changes listed in PROVENANCE.md.
//! Bounded zip reader. Upstream reads packages through JSZip (`readZipParts` in
//! `src/core/xlsx/read/package.ts`); this module keeps its limits and case-insensitive part
//! lookup over the `zip` crate.
//!
//! - Limits: compressed input size, non-directory entry count, declared size per part, and declared
//!   total match upstream. An optional per-part compression-ratio guard (disabled below
//!   [`MIN_RATIO_CHECK_BYTES`], default ratio [`MAX_COMPRESSION_RATIO`]) is strictly safer without
//!   rejecting measured legitimate high-ratio parts. All limits are overridable via [`ZipLimits`].
//!   Declared sizes are checked at open; inflation also counts real bytes so a header that
//!   under-declares its size is rejected before it expands further.
//! - Lazy inflation: opening reads only the central directory. [`ZipPackage::read`] inflates one
//!   part on demand, counting its bytes against the package total.
//! - Lookup: [`ZipPackage::actual`] matches a name exactly, then case-insensitively, like upstream
//!   `SourceIndex.actual`. Names are stored without one leading `/`.

mod error;
mod inflater;
mod range;

use std::collections::HashMap;
use std::io::{self, Cursor, Read, Seek, SeekFrom};

use ::zip::ZipArchive;

pub use error::ZipError;
pub use inflater::{PartInflater, PULL_BYTES};
use range::RangeReader;
pub use range::{Bytes, RangeSource};

/// Largest accepted compressed package (upstream parity).
pub const MAX_INPUT_BYTES: u64 = 50 * 1024 * 1024;
/// Largest number of non-directory entries (upstream parity).
pub const MAX_PARTS: usize = 10_000;
/// Largest total of inflated bytes across all parts (upstream parity).
pub const MAX_UNCOMPRESSED_BYTES: u64 = 300 * 1024 * 1024;
/// Largest inflated size of one part (upstream parity).
pub const MAX_PART_BYTES: u64 = 200 * 1024 * 1024;
/// Default per-part inflated/compressed ratio cap. Upstream has no ratio guard; this default is
/// set well above measured legitimate OOXML parts (~257× on a 21 MiB repeated-paragraph
/// `word/document.xml`) so real files still open. `0` disables the ratio check.
pub const MAX_COMPRESSION_RATIO: u64 = 1_000;
/// Uncompressed size floor for the ratio check. Parts smaller than this skip the ratio guard
/// (absolute size caps still apply). Keeps small high-ratio media / quickStyle parts from being
/// false positives while still catching large zip-bomb declarations early.
pub const MIN_RATIO_CHECK_BYTES: u64 = 10 * 1024 * 1024;

/// Read chunk size; also the granularity at which limits are enforced while inflating.
const CHUNK_BYTES: usize = 64 * 1024;
/// Parts up to this size inflate via `read_to_end`; larger ones read straight into a zeroed buffer.
const SMALL_PART_BYTES: usize = 256 * 1024;
/// Upper bound on the up-front allocation for one part, whatever its declared size.
const MAX_PREALLOCATE_BYTES: u64 = 64 * 1024 * 1024;

/// Size limits for [`ZipPackage::open_with_limits`]. `Default` matches upstream absolute caps and
/// adds the safer ratio-with-floor policy; every field is overridable.
#[derive(Debug, Clone, Copy)]
pub struct ZipLimits {
    pub max_input_bytes: u64,
    pub max_parts: usize,
    pub max_part_bytes: u64,
    pub max_total_bytes: u64,
    /// Max inflated/compressed ratio per part; `0` disables the ratio check entirely.
    pub max_compression_ratio: u64,
    /// Only apply [`Self::max_compression_ratio`] when the part's uncompressed size is at least
    /// this many bytes. `0` applies the ratio to every part.
    pub min_ratio_check_bytes: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_parts: MAX_PARTS,
            max_part_bytes: MAX_PART_BYTES,
            max_total_bytes: MAX_UNCOMPRESSED_BYTES,
            max_compression_ratio: MAX_COMPRESSION_RATIO,
            min_ratio_check_bytes: MIN_RATIO_CHECK_BYTES,
        }
    }
}

impl ZipLimits {
    /// Upstream-parity absolute caps only (no compression-ratio guard).
    pub const fn upstream_parity() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_parts: MAX_PARTS,
            max_part_bytes: MAX_PART_BYTES,
            max_total_bytes: MAX_UNCOMPRESSED_BYTES,
            max_compression_ratio: 0,
            min_ratio_check_bytes: 0,
        }
    }
}

/// One normalised, non-directory part.
struct Entry {
    /// Name with one leading `/` removed.
    name: String,
    /// Index in the zip central directory.
    index: usize,
    /// Declared uncompressed size.
    size: u64,
    /// Declared compressed size (0 when unknown / stored with zero length).
    compressed: u64,
}

fn exceeds_compression_ratio(
    compressed: u64,
    uncompressed: u64,
    ratio: u64,
    min_uncompressed: u64,
) -> bool {
    ratio > 0
        && compressed > 0
        && uncompressed >= min_uncompressed
        && uncompressed > compressed.saturating_mul(ratio)
}

/// Where the archive bytes come from: a full in-memory buffer or a random-access source.
enum Backing<'a> {
    Memory(Cursor<&'a [u8]>),
    Range(RangeReader<'a>),
}

impl Read for Backing<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Memory(r) => r.read(buf),
            Self::Range(r) => r.read(buf),
        }
    }
}

impl Seek for Backing<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::Memory(r) => r.seek(to),
            Self::Range(r) => r.seek(to),
        }
    }
}

/// An opened zip package. Parts are inflated on demand by [`ZipPackage::read`].
pub struct ZipPackage<'a> {
    archive: ZipArchive<Backing<'a>>,
    /// One entry per normalised name, in first-occurrence archive order.
    entries: Vec<Entry>,
    /// Exact name to position in `entries`.
    by_name: HashMap<String, usize>,
    /// Lower-cased name to position in `entries`.
    lower: HashMap<String, usize>,
    limits: ZipLimits,
    /// Bytes inflated by successful `read` / `stream_part` calls.
    inflated_total: u64,
    /// Part names fully inflated by [`Self::read`] or a `stream_part` that ran to EOF.
    parts_read: Vec<String>,
    /// Part names whose inflate started, including streams that stopped early.
    touched_parts: Vec<String>,
}

fn invalid(error: impl std::fmt::Display) -> ZipError {
    ZipError::InvalidArchive(error.to_string())
}

/// The zip crate's "larger than its declared uncompressed size" error (zip 9.0.1, `Crc32Reader`).
fn is_over_declared(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::InvalidData
        && error.to_string().contains("declared uncompressed size")
}

impl<'a> ZipPackage<'a> {
    /// Validate viewer security limits before parsing XML or allocating format models.
    /// The document.xml cap is the React embed's E1 protection (#30).
    pub fn check_viewer_limits(bytes: &[u8]) -> Result<(), ZipError> {
        let package = ZipPackage::open(bytes)?;
        let limit = 25 * 1024 * 1024;
        if let Some(actual) = package.declared_size("word/document.xml") {
            if actual > limit {
                return Err(ZipError::PartTooLarge {
                    name: "word/document.xml".into(),
                    limit,
                    actual,
                });
            }
        }
        Ok(())
    }

    /// Opens a package with the default limits.
    pub fn open(bytes: &'a [u8]) -> Result<Self, ZipError> {
        Self::open_with_limits(bytes, ZipLimits::default())
    }

    /// Opens a package, checking the input size and the declared sizes. No part is inflated.
    pub fn open_with_limits(bytes: &'a [u8], limits: ZipLimits) -> Result<Self, ZipError> {
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limits.max_input_bytes {
            return Err(ZipError::InputTooLarge {
                limit: limits.max_input_bytes,
                actual: bytes.len() as u64,
            });
        }
        let archive = ZipArchive::new(Backing::Memory(Cursor::new(bytes))).map_err(invalid)?;
        Self::from_archive(archive, limits)
    }

    /// Opens a package from a random-access source: reads the end-of-central-directory record and
    /// the central directory (ZIP64 included), then fetches each part by offset on demand. The
    /// same limits as [`Self::open_with_limits`] apply.
    pub fn open_range(source: &'a dyn RangeSource, limits: ZipLimits) -> Result<Self, ZipError> {
        let mut reader = RangeReader::new(source)?;
        let total = reader.total_len();
        if total > limits.max_input_bytes {
            return Err(ZipError::InputTooLarge {
                limit: limits.max_input_bytes,
                actual: total,
            });
        }
        let offset = reader.check_directory()?;
        // A known offset stops the zip parser scanning the whole source for signatures.
        let config = ::zip::read::Config {
            archive_offset: ::zip::read::ArchiveOffset::Known(offset),
        };
        let archive = ZipArchive::with_config(config, Backing::Range(reader)).map_err(invalid)?;
        Self::from_archive(archive, limits)
    }

    fn from_archive(archive: ZipArchive<Backing<'a>>, limits: ZipLimits) -> Result<Self, ZipError> {
        let mut found: Vec<(String, usize, u64, u64)> = Vec::new();
        for index in 0..archive.len() {
            let file = archive.by_index_data(index).map_err(invalid)?;
            if file.is_dir() {
                continue;
            }
            let raw_name = file.name().map_err(invalid)?;
            let name = raw_name.strip_prefix('/').unwrap_or(&raw_name).to_owned();
            found.push((name, index, file.size(), file.compressed_size()));
        }

        if found.len() > limits.max_parts {
            return Err(ZipError::TooManyParts {
                limit: limits.max_parts as u64,
                actual: found.len() as u64,
            });
        }
        let mut declared_total: u64 = 0;
        for (name, _, size, compressed) in &found {
            if *size > limits.max_part_bytes {
                return Err(ZipError::PartTooLarge {
                    name: name.clone(),
                    limit: limits.max_part_bytes,
                    actual: *size,
                });
            }
            if exceeds_compression_ratio(
                *compressed,
                *size,
                limits.max_compression_ratio,
                limits.min_ratio_check_bytes,
            ) {
                return Err(ZipError::CompressionRatio {
                    name: name.clone(),
                    limit: limits.max_compression_ratio,
                    actual: size / compressed.max(&1),
                });
            }
            declared_total = declared_total.saturating_add(*size);
        }
        if declared_total > limits.max_total_bytes {
            return Err(ZipError::TotalTooLarge {
                limit: limits.max_total_bytes,
                actual: declared_total,
            });
        }

        let mut entries: Vec<Entry> = Vec::with_capacity(found.len());
        let mut by_name: HashMap<String, usize> = HashMap::with_capacity(found.len());
        let mut lower: HashMap<String, usize> = HashMap::with_capacity(found.len());
        for (name, index, size, compressed) in found {
            // A later entry with the same normalised name replaces the earlier one in place.
            let pos = match by_name.get(&name) {
                Some(&pos) => {
                    if let Some(slot) = entries.get_mut(pos) {
                        *slot = Entry {
                            name: name.clone(),
                            index,
                            size,
                            compressed,
                        };
                    }
                    pos
                }
                None => {
                    entries.push(Entry {
                        name: name.clone(),
                        index,
                        size,
                        compressed,
                    });
                    by_name.insert(name.clone(), entries.len() - 1);
                    entries.len() - 1
                }
            };
            lower.insert(name.to_lowercase(), pos);
        }

        Ok(Self {
            archive,
            entries,
            by_name,
            lower,
            limits,
            inflated_total: 0,
            parts_read: Vec::new(),
            touched_parts: Vec::new(),
        })
    }

    /// Parts fully inflated, in first-read order.
    pub fn parts_read(&self) -> &[String] {
        &self.parts_read
    }

    /// Parts whose bytes were inflated at least once, including early-stopped streams.
    pub fn touched_parts(&self) -> &[String] {
        &self.touched_parts
    }

    fn note_touch(&mut self, name: &str) {
        if !self.touched_parts.iter().any(|p| p == name) {
            self.touched_parts.push(name.to_owned());
        }
    }

    fn note_full_read(&mut self, name: &str) {
        self.note_touch(name);
        if !self.parts_read.iter().any(|p| p == name) {
            self.parts_read.push(name.to_owned());
        }
    }

    /// Normalised part names, in archive order.
    pub fn part_names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.name.as_str())
    }

    /// Number of parts.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the package has no parts.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn position(&self, name: &str) -> Option<usize> {
        if let Some(&pos) = self.by_name.get(name) {
            return Some(pos);
        }
        self.lower.get(&name.to_lowercase()).copied()
    }

    /// The stored name of a part: exact match first, then case-insensitive.
    pub fn actual(&self, name: &str) -> Option<&str> {
        let entry = self.entries.get(self.position(name)?)?;
        Some(entry.name.as_str())
    }

    /// The declared uncompressed size of a part, if present.
    pub fn declared_size(&self, name: &str) -> Option<u64> {
        let entry = self.entries.get(self.position(name)?)?;
        Some(entry.size)
    }

    /// Inflates one part. `Ok(None)` if no such part exists. Each successful read counts its bytes
    /// against the package total again, so re-reading a part is not free.
    ///
    /// A full read is recorded in [`Self::parts_read`] and [`Self::touched_parts`].
    pub fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>, ZipError> {
        let Some(entry) = self.position(name).and_then(|pos| self.entries.get(pos)) else {
            return Ok(None);
        };
        let (index, declared, compressed) = (entry.index, entry.size, entry.compressed);
        let stored_name = entry.name.clone();
        let (out, produced) = if declared <= MAX_PREALLOCATE_BYTES {
            (
                self.inflate_into(index, declared, compressed, &stored_name)?,
                declared,
            )
        } else {
            // Huge parts grow incrementally so a lying header cannot commit memory up front.
            let mut out: Vec<u8> =
                Vec::with_capacity(usize::try_from(MAX_PREALLOCATE_BYTES).unwrap_or(0));
            let (produced, finished) =
                self.inflate(index, declared, compressed, &stored_name, |chunk| {
                    out.extend_from_slice(chunk);
                    true
                })?;
            if !finished || produced != declared {
                return Err(ZipError::SizeMismatch { name: stored_name });
            }
            (out, produced)
        };
        self.inflated_total = self.inflated_total.saturating_add(produced);
        self.note_full_read(&stored_name);
        Ok(Some(out))
    }

    /// Inflate `name` in chunks. `on_chunk` returns `false` to stop before EOF (the rest of the
    /// deflate stream is not read). `Ok(Some(true))` means the part was fully inflated;
    /// `Ok(Some(false))` means the callback stopped early. Missing parts are `Ok(None)` and are
    /// not recorded.
    ///
    /// Full inflates land in [`Self::parts_read`]. Any inflate that starts, including an early
    /// stop, lands in [`Self::touched_parts`].
    pub fn stream_part<F>(&mut self, name: &str, on_chunk: F) -> Result<Option<bool>, ZipError>
    where
        F: FnMut(&[u8]) -> bool,
    {
        let Some(entry) = self.position(name).and_then(|pos| self.entries.get(pos)) else {
            return Ok(None);
        };
        let (index, declared, compressed) = (entry.index, entry.size, entry.compressed);
        let stored_name = entry.name.clone();
        let (produced, finished) =
            self.inflate(index, declared, compressed, &stored_name, on_chunk)?;
        self.inflated_total = self.inflated_total.saturating_add(produced);
        if finished {
            self.note_full_read(&stored_name);
        } else {
            self.note_touch(&stored_name);
        }
        Ok(Some(finished))
    }

    /// A resumable inflater for `name` over the same bytes this package was opened on (see
    /// [`PartInflater`]). `Ok(None)` when the part is absent. Encrypted entries and methods other
    /// than stored/deflate are rejected.
    pub fn part_inflater(&mut self, name: &str) -> Result<Option<PartInflater>, ZipError> {
        let Some(entry) = self.position(name).and_then(|pos| self.entries.get(pos)) else {
            return Ok(None);
        };
        let (index, declared, compressed) = (entry.index, entry.size, entry.compressed);
        let stored_name = entry.name.clone();
        let file = self.archive.by_index_raw(index).map_err(invalid)?;
        let method = match file.compression() {
            ::zip::CompressionMethod::Stored => inflater::Method::Stored,
            ::zip::CompressionMethod::Deflated => inflater::Method::Deflated,
            other => {
                return Err(ZipError::InvalidArchive(format!(
                    "{stored_name}: unsupported compression method {other:?}"
                )))
            }
        };
        if file.encrypted() {
            return Err(ZipError::InvalidArchive(format!(
                "{stored_name}: encrypted entry"
            )));
        }
        let start = file
            .data_start()
            .and_then(|o| usize::try_from(o).ok())
            .ok_or_else(|| invalid(format!("{stored_name}: data offset unavailable")))?;
        let crc = file.crc32();
        drop(file);
        let inflater = PartInflater::new(
            stored_name.clone(),
            method,
            start,
            compressed,
            declared,
            crc,
            self.limits,
            self.inflated_total,
        )?;
        self.inflated_total = self.inflated_total.saturating_add(declared);
        self.note_touch(&stored_name);
        Ok(Some(inflater))
    }

    /// Inflates a whole part straight into one exactly-sized buffer (no chunk buffer, no second copy).
    /// The same size, ratio and total checks as [`Self::inflate`] apply.
    #[inline(never)]
    fn inflate_into(
        &mut self,
        index: usize,
        declared: u64,
        compressed: u64,
        stored_name: &str,
    ) -> Result<Vec<u8>, ZipError> {
        let mismatch = || ZipError::SizeMismatch {
            name: stored_name.to_owned(),
        };
        let max_total = self.limits.max_total_bytes;
        // Declared size is already bounded by `max_part_bytes` and the package total at open.
        if self.inflated_total.saturating_add(declared) > max_total {
            return Err(ZipError::TotalTooLarge {
                limit: max_total,
                actual: self.inflated_total.saturating_add(declared),
            });
        }
        if exceeds_compression_ratio(
            compressed,
            declared,
            self.limits.max_compression_ratio,
            self.limits.min_ratio_check_bytes,
        ) {
            return Err(ZipError::CompressionRatio {
                name: stored_name.to_owned(),
                limit: self.limits.max_compression_ratio,
                actual: declared / compressed.max(1),
            });
        }
        let len = usize::try_from(declared).map_err(|_| mismatch())?;
        let mut file = self.archive.by_index(index).map_err(invalid)?;
        if len <= SMALL_PART_BYTES {
            // `read_to_end` fills spare capacity directly (no zeroing pass); its adaptive read size
            // starts small, so it is only used for small parts.
            let mut out: Vec<u8> = Vec::with_capacity(len);
            match (&mut file)
                .take(declared.saturating_add(1))
                .read_to_end(&mut out)
            {
                Ok(_) => {}
                Err(e) if is_over_declared(&e) => return Err(mismatch()),
                Err(e) => return Err(invalid(e)),
            }
            if out.len() != len {
                return Err(mismatch());
            }
            return Ok(out);
        }
        let mut out = vec![0u8; len];
        let mut filled = 0usize;
        while filled < len {
            let Some(dst) = out.get_mut(filled..) else {
                return Err(mismatch());
            };
            match file.read(dst) {
                Ok(0) => return Err(mismatch()),
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if is_over_declared(&e) => return Err(mismatch()),
                Err(e) => return Err(invalid(e)),
            }
        }
        // The stream must end exactly at the declared size (this read also runs the CRC check).
        let mut probe = [0u8; 1];
        loop {
            match file.read(&mut probe) {
                Ok(0) => break,
                Ok(_) => return Err(mismatch()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) if is_over_declared(&e) => return Err(mismatch()),
                Err(e) => return Err(invalid(e)),
            }
        }
        Ok(out)
    }

    /// Returns `(bytes produced, ran to EOF)`.
    #[inline(never)]
    fn inflate<F>(
        &mut self,
        index: usize,
        declared: u64,
        compressed: u64,
        stored_name: &str,
        mut on_chunk: F,
    ) -> Result<(u64, bool), ZipError>
    where
        F: FnMut(&[u8]) -> bool,
    {
        let max_total = self.limits.max_total_bytes;
        let max_ratio = self.limits.max_compression_ratio;
        let min_ratio_bytes = self.limits.min_ratio_check_bytes;
        let inflated_total = self.inflated_total;

        let mut file = self.archive.by_index(index).map_err(invalid)?;
        let mut buf = vec![0u8; CHUNK_BYTES];
        // One byte past the declared size, so an over-long stream is seen and stopped.
        let mut limited = (&mut file).take(declared.saturating_add(1));
        let mut produced_total: u64 = 0;
        loop {
            let n = match limited.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                // The zip crate enforces the header's declared size itself (same condition as
                // `take` below) and reports it as an io error; it is a size mismatch, not corruption.
                Err(e) if is_over_declared(&e) => {
                    return Err(ZipError::SizeMismatch {
                        name: stored_name.to_owned(),
                    });
                }
                Err(e) => return Err(invalid(e)),
            };
            let produced = produced_total.saturating_add(n as u64);
            if produced > declared {
                return Err(ZipError::SizeMismatch {
                    name: stored_name.to_owned(),
                });
            }
            if exceeds_compression_ratio(compressed, produced, max_ratio, min_ratio_bytes) {
                return Err(ZipError::CompressionRatio {
                    name: stored_name.to_owned(),
                    limit: max_ratio,
                    actual: produced / compressed.max(1),
                });
            }
            if inflated_total.saturating_add(produced) > max_total {
                return Err(ZipError::TotalTooLarge {
                    limit: max_total,
                    actual: inflated_total.saturating_add(produced),
                });
            }
            produced_total = produced;
            let keep_going = if let Some(chunk) = buf.get(..n) {
                on_chunk(chunk)
            } else {
                true
            };
            if !keep_going {
                return Ok((produced_total, false));
            }
        }
        if produced_total != declared {
            return Err(ZipError::SizeMismatch {
                name: stored_name.to_owned(),
            });
        }
        if exceeds_compression_ratio(compressed, produced_total, max_ratio, min_ratio_bytes) {
            return Err(ZipError::CompressionRatio {
                name: stored_name.to_owned(),
                limit: max_ratio,
                actual: produced_total / compressed.max(1),
            });
        }
        Ok((produced_total, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_rejects_large_document_before_inflation() {
        // Catches: a small ZIP expanding document.xml past 25 MiB reaching pagination and hanging.
        let limit = 25 * 1024 * 1024;
        let payload = vec![0; 28_000]; // Stay below the existing 1000x ratio ceiling.
        let bytes = include_bytes!("../../../../../fixtures/fuzz/zip/docx-document-over-25mib.zip");
        let error = ZipPackage::check_viewer_limits(bytes).unwrap_err();
        assert_eq!(error.kind(), "part_too_large");
        assert_eq!(
            error.sizes(),
            Some((u64::from(limit), u64::from(limit + 1)))
        );
        let boundary = stored_zip(&[("word/document.xml", &payload, limit)]);
        ZipPackage::check_viewer_limits(&boundary).unwrap();
    }

    /// Builds a zip of stored (method 0) entries. Each entry is `(name, data, declared size)`; the
    /// headers record `data.len()` as the compressed size, so `declared` may lie about the content.
    fn stored_zip(parts: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data, declared) in parts {
            let offset = u32::try_from(out.len()).unwrap_or(u32::MAX);
            let crc = crc32fast::hash(data);
            let comp = u32::try_from(data.len()).unwrap_or(u32::MAX);
            let name_len = u16::try_from(name.len()).unwrap_or(u16::MAX);
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&[0u8; 2]); // flags
            out.extend_from_slice(&[0u8; 2]); // method: stored
            out.extend_from_slice(&[0u8; 4]); // time, date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp.to_le_bytes());
            out.extend_from_slice(&declared.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&[0u8; 2]); // extra length
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&[0u8; 2]); // flags
            central.extend_from_slice(&[0u8; 2]); // method
            central.extend_from_slice(&[0u8; 4]); // time, date
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&comp.to_le_bytes());
            central.extend_from_slice(&declared.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&[0u8; 8]); // extra, comment, disk, internal attr
            central.extend_from_slice(&[0u8; 4]); // external attr
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = u32::try_from(out.len()).unwrap_or(u32::MAX);
        let count = u16::try_from(parts.len()).unwrap_or(u16::MAX);
        let cd_size = u32::try_from(central.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]); // disk numbers
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&[0u8; 2]); // comment length
        out
    }

    // Catches: an entry whose headers under-declare its size (zip-bomb style) being inflated past the declared size instead of rejected.
    #[test]
    fn under_declared_part_is_rejected_while_reading() {
        let data = vec![b'x'; 4096];
        let bytes = stored_zip(&[("xl/big.bin", &data, 16)]);
        let mut pkg =
            ZipPackage::open(&bytes).expect("the limit is enforced while reading, not at open");
        assert!(matches!(
            pkg.read("xl/big.bin"),
            Err(ZipError::SizeMismatch { .. })
        ));
    }

    fn deflate_headers(name: &[u8], compressed_len: u32, declared: u32) -> Vec<u8> {
        let mut local = Vec::new();
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&8u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&compressed_len.to_le_bytes());
        local.extend_from_slice(&declared.to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name);
        local.extend(std::iter::repeat_n(0x01, compressed_len as usize));

        let mut central = Vec::new();
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&compressed_len.to_le_bytes());
        central.extend_from_slice(&declared.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(name);

        let cd_offset = local.len() as u32;
        let mut bytes = local;
        bytes.extend_from_slice(&central);
        bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&(central.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&cd_offset.to_le_bytes());
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    // Catches: two parts whose declared sizes sum past MAX_UNCOMPRESSED_BYTES being accepted
    // (zip-bomb via aggregate total, each part under MAX_PART_BYTES). Ratio guard is off so this
    // asserts the absolute package ceiling, not the per-part compression-ratio path.
    #[test]
    fn declared_total_uncompressed_rejected_at_open() {
        // 160 MiB + 160 MiB = 320 MiB > 300 MiB package ceiling; each under the 200 MiB part cap.
        let per = (160 * 1024 * 1024) as u32;
        assert!((per as u64) < MAX_PART_BYTES);
        assert!((per as u64) * 2 > MAX_UNCOMPRESSED_BYTES);
        let bytes = stored_zip(&[("a.bin", b"x", per), ("b.bin", b"y", per)]);
        let limits = ZipLimits {
            max_compression_ratio: 0,
            ..ZipLimits::default()
        };
        assert!(matches!(
            ZipPackage::open_with_limits(&bytes, limits),
            Err(ZipError::TotalTooLarge { .. })
        ));
    }

    // Catches: a large deflate entry declaring uncompressed >> compressed * MAX_COMPRESSION_RATIO
    // (above the size floor) slipping past absolute size caps.
    #[test]
    fn declared_compression_ratio_rejected_at_open() {
        // 11 MiB declared / 1 compressed byte → ratio ≫ 1000 and above the 10 MiB floor.
        let declared = (MIN_RATIO_CHECK_BYTES + 1024 * 1024) as u32;
        const {
            assert!(MIN_RATIO_CHECK_BYTES > 0);
            assert!(MAX_COMPRESSION_RATIO > 0);
        }
        assert!((declared as u64) > MIN_RATIO_CHECK_BYTES);
        assert!((declared as u64) > MAX_COMPRESSION_RATIO); // 1-byte compressed ⇒ ratio == declared
        let bytes = deflate_headers(b"bomb.bin", 1, declared);
        assert!(matches!(
            ZipPackage::open(&bytes),
            Err(ZipError::CompressionRatio { .. })
        ));
    }

    // Catches: rejecting a small high-ratio part that is under the size floor (legitimate media /
    // quickStyle parts and our <10 MiB repeated-paragraph fixtures must still open).
    #[test]
    fn compression_ratio_skipped_below_size_floor() {
        // 50 KiB declared / 1 compressed → ratio 50_000, but under the 10 MiB floor.
        let bytes = deflate_headers(b"small.bin", 1, 50_000);
        ZipPackage::open(&bytes).expect("below floor: absolute caps only");
    }

    // Catches: ZipLimits::upstream_parity disabling the ratio guard so callers can match JSZip.
    #[test]
    fn upstream_parity_limits_skip_ratio_guard() {
        let declared = (MIN_RATIO_CHECK_BYTES + 1024 * 1024) as u32;
        let bytes = deflate_headers(b"bomb.bin", 1, declared);
        ZipPackage::open_with_limits(&bytes, ZipLimits::upstream_parity())
            .expect("upstream_parity has no ratio guard");
    }

    // Catches: a ~255× legitimate repeated-paragraph document.xml (7 MiB, under the 10 MiB floor)
    // being rejected by a naive global ratio cap of 200.
    #[test]
    fn legitimate_repeated_paragraphs_50k_opens() {
        let bytes =
            include_bytes!("../../../../../fixtures/fuzz/docx/repeated-paragraphs-50k.docx");
        let mut pkg = ZipPackage::open(bytes).expect("opens under default limits");
        let doc = pkg
            .read("word/document.xml")
            .expect("read")
            .expect("present");
        assert!(doc.len() > 6_000_000, "expected ~7 MiB document.xml");
    }

    // Catches: a ~257× legitimate 21 MiB document.xml (above the floor) being rejected because the
    // ratio cap was set too close to real-world high-ratio text parts.
    #[test]
    fn legitimate_repeated_paragraphs_150k_opens() {
        let bytes =
            include_bytes!("../../../../../fixtures/fuzz/docx/repeated-paragraphs-150k.docx");
        let mut pkg = ZipPackage::open(bytes).expect("opens; 257x < default ratio 1000");
        let doc = pkg
            .read("word/document.xml")
            .expect("read")
            .expect("present");
        assert!(doc.len() > 20_000_000, "expected ~21 MiB document.xml");
    }

    // Catches: 100k styled empty rows xlsx rejected by an over-aggressive ratio policy.
    #[test]
    fn legitimate_repeated_empty_rows_100k_xlsx_opens() {
        let bytes =
            include_bytes!("../../../../../fixtures/fuzz/xlsx/repeated-empty-rows-100k.xlsx");
        let mut pkg = ZipPackage::open(bytes).expect("opens");
        let sheet = pkg
            .read("xl/worksheets/sheet1.xml")
            .expect("read")
            .expect("present");
        assert!(sheet.len() > 3_000_000);
    }

    // Catches: part lookup being case-sensitive or keeping the leading '/', unlike SourceIndex.actual.
    #[test]
    fn lookup_strips_leading_slash_and_ignores_case() {
        let bytes = stored_zip(&[
            ("/[Content_Types].xml", b"ct", 2),
            ("XL/", b"", 0),
            ("XL/Workbook.xml", b"wb", 2),
        ]);
        let mut pkg = ZipPackage::open(&bytes).expect("opens");
        let names: Vec<&str> = pkg.part_names().collect();
        assert_eq!(names, ["[Content_Types].xml", "XL/Workbook.xml"]);
        assert_eq!(
            pkg.read("xl/workbook.xml").expect("reads"),
            Some(b"wb".to_vec())
        );
        assert_eq!(pkg.actual("xl/WORKBOOK.xml"), Some("XL/Workbook.xml"));
    }
}
