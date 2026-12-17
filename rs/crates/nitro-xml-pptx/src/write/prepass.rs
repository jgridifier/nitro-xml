// SPDX-License-Identifier: MIT
//! The package the writer overlays the edits onto: the opened deck with the whole-deck design
//! changes applied first (Design > Slide Size, `page_size`; Variants > Colors and Fonts,
//! `theme_scheme`). The view refresh saves after every edit, so the last result is cached.

use std::cell::RefCell;
use std::sync::Arc;

use super::{page_size, theme_scheme};
use crate::edit::host::PptxHost;
use crate::edit::slide_size::PageTransform;
use crate::edit::theme_variant::ThemeVariant;

/// The design changes a package was prepared with.
type Design = (Option<PageTransform>, Option<ThemeVariant>);

/// A prepared package: the fingerprint of the package it came from, the changes, the bytes.
type Prepared = (u64, Design, Arc<[u8]>);

thread_local! {
    static LAST: RefCell<Option<Prepared>> = const { RefCell::new(None) };
}

fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

/// `bytes` with `host`'s design changes, from a one-entry cache when nothing changed.
pub fn prepared_package(bytes: &[u8], host: &PptxHost) -> Result<Arc<[u8]>, String> {
    let key = fingerprint(bytes);
    let design: Design = (host.page, host.theme_variant.clone());
    if let Some(hit) = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(k, d, _)| *k == key && *d == design)
            .map(|(_, _, out)| Arc::clone(out))
    }) {
        return Ok(hit);
    }
    let out: Arc<[u8]> = Arc::from(prepare(bytes, host)?);
    LAST.with(|last| *last.borrow_mut() = Some((key, design, Arc::clone(&out))));
    Ok(out)
}

/// `bytes` with `host`'s design changes (uncached).
pub fn prepare(bytes: &[u8], host: &PptxHost) -> Result<Vec<u8>, String> {
    let mut out = match &host.theme_variant {
        Some(variant) => theme_scheme::apply_theme_variant(bytes, variant)?,
        None => bytes.to_vec(),
    };
    if let Some(page) = &host.page {
        out = page_size::scale_package(&out, page)?;
    }
    Ok(out)
}
