// SPDX-License-Identifier: MIT
//! Ids for the parts that name things by GUID (modern comments of PowerPoint, threaded comments of Excel).

/// A brace GUID (`{8-4-4-4-12}`) made from `seed`, different from every id `taken` reports. Ids only need to be
/// unique in the file, so a hash of the seed is enough (wasm has no random source here).
pub fn guid_from(seed: &str, taken: impl Fn(&str) -> bool) -> String {
    fn mix(h: &mut u64, bytes: &[u8]) {
        for b in bytes {
            *h ^= u64::from(*b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    mix(&mut h, seed.as_bytes());
    loop {
        let a = h;
        let b = a.rotate_left(29).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let id = format!(
            "{{{:08X}-{:04X}-4{:03X}-A{:03X}-{:012X}}}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xfff,
            (b >> 52) & 0xfff,
            b & 0xffff_ffff_ffff
        );
        if !taken(&id) {
            return id;
        }
        mix(&mut h, b"again");
    }
}
