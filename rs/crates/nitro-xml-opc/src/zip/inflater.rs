// SPDX-License-Identifier: MIT
//! Resumable inflate of one zip part (#744).
//!
//! [`ZipPackage::stream_part`](super::ZipPackage::stream_part) pushes chunks into a callback and
//! cannot be paused. [`PartInflater`] is the pull-model equivalent: it owns no input, so the
//! caller keeps the package bytes and passes them to every [`PartInflater::pull`]; each call
//! inflates about [`PULL_BYTES`] and returns, so a slow consumer simply stops calling. The same
//! limits as the push path apply (declared size, per-package total, compression ratio, CRC-32).

use flate2::{Crc, Decompress, FlushDecompress, Status};

use super::error::ZipError;
use super::{exceeds_compression_ratio, ZipLimits};

/// Inflated bytes produced per [`PartInflater::pull`] (at most).
pub const PULL_BYTES: usize = 64 * 1024;

/// How the part is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Method {
    Stored,
    Deflated,
}

pub struct PartInflater {
    name: String,
    method: Method,
    /// Absolute offset in the package bytes of the next compressed byte.
    pos: usize,
    /// Absolute end offset of the compressed data.
    end: usize,
    declared: u64,
    compressed: u64,
    expected_crc: u32,
    limits: ZipLimits,
    inflated_before: u64,
    produced: u64,
    dec: Decompress,
    crc: Crc,
    finished: bool,
}

impl PartInflater {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        name: String,
        method: Method,
        start: usize,
        compressed: u64,
        declared: u64,
        expected_crc: u32,
        limits: ZipLimits,
        inflated_before: u64,
    ) -> Result<Self, ZipError> {
        let end = usize::try_from(compressed)
            .ok()
            .and_then(|c| start.checked_add(c))
            .ok_or_else(|| ZipError::InvalidArchive("part extent overflows".to_owned()))?;
        Ok(Self {
            name,
            method,
            pos: start,
            end,
            declared,
            compressed,
            expected_crc,
            limits,
            inflated_before,
            produced: 0,
            dec: Decompress::new(false),
            crc: Crc::new(),
            finished: false,
        })
    }

    /// Inflate the next piece of the part into `out` (appended). Returns `Ok(true)` once the
    /// whole part has been produced and verified; after that further calls return `Ok(true)`
    /// without output.
    pub fn pull(&mut self, data: &[u8], out: &mut Vec<u8>) -> Result<bool, ZipError> {
        if self.finished {
            return Ok(true);
        }
        let name = &self.name;
        let input = data.get(self.pos..self.end).ok_or_else(|| {
            ZipError::InvalidArchive(format!("{name}: data extent outside the package"))
        })?;
        let before = out.len();
        let eof = match self.method {
            Method::Stored => {
                let n = input.len().min(PULL_BYTES);
                out.extend_from_slice(&input[..n]);
                self.pos += n;
                n == input.len()
            }
            Method::Deflated => {
                out.reserve(PULL_BYTES);
                let cap = before + PULL_BYTES;
                let (in0, out0) = (self.dec.total_in(), self.dec.total_out());
                // Read-only view limited so the output Vec never grows past `cap`.
                let status = self
                    .dec
                    .decompress_vec(input, out, FlushDecompress::None)
                    .map_err(|e| ZipError::InvalidArchive(format!("{name}: {e}")))?;
                debug_assert!(out.len() <= cap.max(out.capacity()));
                let consumed = (self.dec.total_in() - in0) as usize;
                let made = self.dec.total_out() - out0;
                self.pos += consumed;
                match status {
                    Status::StreamEnd => true,
                    Status::Ok | Status::BufError => {
                        if consumed == 0 && made == 0 {
                            return Err(ZipError::InvalidArchive(format!(
                                "{name}: deflate stream is truncated"
                            )));
                        }
                        false
                    }
                }
            }
        };
        let fresh = &out[before..];
        self.crc.update(fresh);
        self.produced = self.produced.saturating_add(fresh.len() as u64);
        if self.produced > self.declared {
            return Err(ZipError::SizeMismatch { name: name.clone() });
        }
        let ZipLimits {
            max_total_bytes,
            max_compression_ratio,
            min_ratio_check_bytes,
            ..
        } = self.limits;
        if exceeds_compression_ratio(
            self.compressed,
            self.produced,
            max_compression_ratio,
            min_ratio_check_bytes,
        ) {
            return Err(ZipError::CompressionRatio {
                name: name.clone(),
                limit: max_compression_ratio,
                actual: self.produced / self.compressed.max(1),
            });
        }
        if self.inflated_before.saturating_add(self.produced) > max_total_bytes {
            return Err(ZipError::TotalTooLarge {
                limit: max_total_bytes,
                actual: self.inflated_before.saturating_add(self.produced),
            });
        }
        if eof {
            if self.produced != self.declared {
                return Err(ZipError::SizeMismatch { name: name.clone() });
            }
            if self.crc.sum() != self.expected_crc {
                return Err(ZipError::InvalidArchive(format!("{name}: CRC-32 mismatch")));
            }
            self.finished = true;
        }
        Ok(eof)
    }
}
