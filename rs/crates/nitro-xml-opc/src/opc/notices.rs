// SPDX-License-Identifier: MIT
//! Content the viewer opened but cannot draw in full, named so the user is told.
//!
//! A thread-local list like [`super::limits`] (the wasm worker is single-threaded): a painter
//! records a [`Notice`] naming the part and what is left out, and the wasm boundary drains the list
//! into warnings and the diagnostics `unsupported` bucket. Nothing changes in what is painted.

use std::cell::RefCell;

/// One piece of content a painter leaves out.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    /// Diagnostic code, `unsupported_content` for left-out content.
    pub code: &'static str,
    pub part: String,
    pub message: String,
}

thread_local! {
    static NOTICES: RefCell<Vec<Notice>> = const { RefCell::new(Vec::new()) };
}

/// Most notices kept per drain; painters run on every frame, so the same notice is also deduplicated.
const MAX_NOTICES: usize = 100;

/// Record a notice. Repeats of the same part and message (a repaint) and notices past the cap are
/// not kept; the diagnostics side deduplicates by message too.
pub fn note(notice: Notice) {
    NOTICES.with(|n| {
        let mut n = n.borrow_mut();
        if n.len() < MAX_NOTICES && !n.contains(&notice) {
            n.push(notice);
        }
    });
}

/// Take (and clear) the notices recorded since the last call.
pub fn take_notices() -> Vec<Notice> {
    NOTICES.with(|n| std::mem::take(&mut *n.borrow_mut()))
}
