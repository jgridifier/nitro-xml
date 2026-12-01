// SPDX-License-Identifier: MIT
//! Fuzz the random-access zip open: arbitrary bytes behind a `RangeSource`, then read every part.
//! When the in-memory open also succeeds, both must list the same parts.
#![no_main]

use libfuzzer_sys::fuzz_target;
use nitro_xml_opc::zip::{ZipLimits, ZipPackage};

fuzz_target!(|data: &[u8]| {
    let source: Vec<u8> = data.to_vec();
    let Ok(mut ranged) = ZipPackage::open_range(&source, ZipLimits::default()) else {
        return;
    };
    let names: Vec<String> = ranged.part_names().map(str::to_owned).collect();
    if let Ok(memory) = ZipPackage::open(data) {
        assert!(memory.part_names().eq(names.iter().map(String::as_str)));
    }
    for name in names {
        let _ = ranged.read(&name);
    }
});
