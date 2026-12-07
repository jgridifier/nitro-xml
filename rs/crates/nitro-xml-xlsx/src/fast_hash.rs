// SPDX-License-Identifier: MIT
//! Multiply-rotate hasher for small integer keys (cell coordinates, string indices).
//!
//! std's SipHash costs more than the work around it for `u32` / `usize` keys and the keys are
//! never attacker-chosen hash-flood inputs here (they index into one already-parsed sheet).

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default, Clone, Copy)]
pub struct FastHasher(u64);

const K: u64 = 0x517c_c1b7_2722_0a95;

impl FastHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(K);
    }
}

impl Hasher for FastHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut w = [0u8; 8];
            w[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(w));
        }
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(u64::from(i));
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

pub type FastBuild = BuildHasherDefault<FastHasher>;
pub type FastMap<K, V> = HashMap<K, V, FastBuild>;
pub type FastSet<K> = HashSet<K, FastBuild>;

/// [`FastHasher`] with the high product bits rotated into the low bits. Keys that are multiples
/// of a power of two (`row * 16384 + col` with col 0) otherwise all land in one bucket.
#[derive(Default, Clone, Copy)]
pub struct SpreadHasher(FastHasher);

impl Hasher for SpreadHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0.write_u32(i);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0.write_u64(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0.write_usize(i);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0.finish().rotate_left(26)
    }
}

pub type SpreadBuild = BuildHasherDefault<SpreadHasher>;
pub type SpreadMap<K, V> = HashMap<K, V, SpreadBuild>;
pub type SpreadSet<K> = HashSet<K, SpreadBuild>;
