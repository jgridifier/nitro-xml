// SPDX-License-Identifier: MIT
//! Random-access package source. [`RangeSource`] is the one seam every byte source plugs into
//! (in-memory buffer today; HTTP range, object store or a local path later), so a package opens
//! from its end-of-central-directory record and each part is fetched by offset on demand.
//!
//! Async hosts (WASM `fetch`, S3) adapt at this boundary: the sync trait is the core contract, so
//! an async source resolves the byte ranges the caller names before the call (or is driven from a
//! worker that blocks on its own runtime). The core never awaits.

use std::io::{self, Read, Seek, SeekFrom};

use super::ZipError;

/// Owned bytes returned by a [`RangeSource`] read.
pub type Bytes = Vec<u8>;

/// A random-access byte source of known length.
// `len` is fallible by contract (#732), so it cannot pair with an infallible `is_empty`.
#[allow(clippy::len_without_is_empty)]
pub trait RangeSource {
    /// Total length in bytes.
    fn len(&self) -> Result<u64, ZipError>;
    /// Exactly `len` bytes starting at `off`; a short result is a [`ZipError::SourceRead`].
    fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError>;
}

fn slice_at(data: &[u8], off: u64, len: u32) -> Result<Bytes, ZipError> {
    let short = || ZipError::SourceRead(format!("range {off}+{len} is outside the source"));
    let start = usize::try_from(off).map_err(|_| short())?;
    let end = start.checked_add(len as usize).ok_or_else(short)?;
    data.get(start..end).map(<[u8]>::to_vec).ok_or_else(short)
}

impl RangeSource for Vec<u8> {
    fn len(&self) -> Result<u64, ZipError> {
        Ok(self.as_slice().len() as u64)
    }
    fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError> {
        slice_at(self, off, len)
    }
}

/// Smallest fetch issued to the source; keeps the many tiny reads of the zip parser to a few calls.
const WINDOW_BYTES: u64 = 16 * 1024;

/// `Read + Seek` over a [`RangeSource`] with a single read-ahead window.
pub(crate) struct RangeReader<'a> {
    source: &'a dyn RangeSource,
    len: u64,
    pos: u64,
    win_start: u64,
    win: Bytes,
}

impl<'a> RangeReader<'a> {
    pub(crate) fn new(source: &'a dyn RangeSource) -> Result<Self, ZipError> {
        Ok(Self {
            len: source.len()?,
            source,
            pos: 0,
            win_start: 0,
            win: Vec::new(),
        })
    }

    pub(crate) fn total_len(&self) -> u64 {
        self.len
    }

    /// Exactly `len` bytes at `off` (through the window), or a typed error.
    fn bytes_at(&mut self, off: u64, len: usize) -> Result<Bytes, ZipError> {
        self.seek(SeekFrom::Start(off))
            .map_err(|e| ZipError::SourceRead(e.to_string()))?;
        let mut out = vec![0u8; len];
        self.read_exact(&mut out)
            .map_err(|e| ZipError::SourceRead(e.to_string()))?;
        Ok(out)
    }

    /// Reads the EOCD (and ZIP64 records) and checks the central directory lies inside the
    /// source, so a truncated or lying directory is a typed error before the zip parser runs.
    /// Returns the archive offset (bytes prepended before the zip), which lets the zip parser skip
    /// its whole-file signature scan.
    pub(crate) fn check_directory(&mut self) -> Result<u64, ZipError> {
        const EOCD_LEN: u64 = 22;
        const MAX_COMMENT: u64 = 65_535;
        if self.len < EOCD_LEN {
            return Err(ZipError::EocdMissing);
        }
        let mut tail_len = self.len.min(4096);
        let (tail, tail_start, eocd_at) = loop {
            let start = self.len - tail_len;
            let tail = self.bytes_at(start, tail_len as usize)?;
            if let Some(at) = find_eocd(&tail) {
                break (tail, start, at);
            }
            let max_tail = self.len.min(EOCD_LEN + MAX_COMMENT);
            if tail_len >= max_tail {
                return Err(ZipError::EocdMissing);
            }
            tail_len = max_tail;
        };
        let eocd = tail
            .get(eocd_at..eocd_at + 22)
            .ok_or(ZipError::EocdMissing)?;
        let eocd_pos = tail_start + eocd_at as u64;
        let mut entries = u64::from(le16(eocd, 10));
        let mut cd_size = u64::from(le32(eocd, 12));
        let mut cd_off = u64::from(le32(eocd, 16));
        // The directory must end before the EOCD, or before the ZIP64 EOCD record ahead of it.
        let mut limit = eocd_pos;

        let wide = entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF;
        if wide && eocd_pos >= 20 {
            let locator = self.bytes_at(eocd_pos - 20, 20)?;
            if le32(&locator, 0) == 0x0706_4b50 {
                let stated = le64(&locator, 8);
                let fallback = eocd_pos.checked_sub(76);
                let mut record = None;
                for at in [Some(stated), fallback].into_iter().flatten() {
                    if at.checked_add(56).is_none_or(|end| end > eocd_pos - 20) {
                        continue;
                    }
                    let r = self.bytes_at(at, 56)?;
                    if le32(&r, 0) == 0x0606_4b50 {
                        record = Some((at, r));
                        break;
                    }
                }
                let Some((at, r)) = record else {
                    return Err(ZipError::CdTruncated);
                };
                entries = le64(&r, 32);
                cd_size = le64(&r, 40);
                cd_off = le64(&r, 48);
                limit = at;
            }
        }
        let end = cd_off.checked_add(cd_size).ok_or(ZipError::CdTruncated)?;
        // Every central header is at least 46 bytes.
        let min_size = entries.checked_mul(46).ok_or(ZipError::CdTruncated)?;
        if end > limit || cd_size < min_size {
            return Err(ZipError::CdTruncated);
        }
        Ok(limit - end)
    }
}

fn find_eocd(tail: &[u8]) -> Option<usize> {
    let last = tail.len().checked_sub(22)?;
    (0..=last).rev().find(|&at| {
        tail.get(at..at + 4) == Some(&[0x50, 0x4b, 0x05, 0x06][..])
            && at + 22 + usize::from(le16(tail, at + 20)) <= tail.len()
    })
}

pub(super) fn le16(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}
pub(super) fn le32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}
pub(super) fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

impl Read for RangeReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let in_window =
            self.pos >= self.win_start && self.pos - self.win_start < self.win.len() as u64;
        if !in_window {
            let want = (buf.len() as u64)
                .max(WINDOW_BYTES)
                .min(self.len - self.pos)
                .min(u64::from(u32::MAX));
            let got = self
                .source
                .read_at(self.pos, want as u32)
                .map_err(io::Error::other)?;
            if got.len() as u64 != want {
                return Err(io::Error::other(ZipError::SourceRead(format!(
                    "asked for {want} bytes at {}, got {}",
                    self.pos,
                    got.len()
                ))));
            }
            self.win_start = self.pos;
            self.win = got;
        }
        let from = (self.pos - self.win_start) as usize;
        let src = self.win.get(from..).unwrap_or_default();
        let n = src.len().min(buf.len());
        let (head, _) = src.split_at(n);
        let (dst, _) = buf.split_at_mut(n);
        dst.copy_from_slice(head);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for RangeReader<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let bad = || io::Error::new(io::ErrorKind::InvalidInput, "seek before start of source");
        let next = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        };
        self.pos = next.ok_or_else(bad)?;
        Ok(self.pos)
    }
}
