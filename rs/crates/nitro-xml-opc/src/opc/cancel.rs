// SPDX-License-Identifier: MIT
//! Cooperative cancellation for a synchronous open.
//!
//! One thread-local flag. The core calls [`checkpoint`] at part-read, inflate-chunk and
//! body-block boundaries; once the flag is set the next checkpoint returns
//! [`OpcError::Aborted`]. A single-threaded WASM `openDocument` call cannot see a flag raised
//! from JS while it runs, so [`request_after`] lets a native test cancel from the inside.
//! Host-side mid-parse cancel needs the chunked open driver (#736/#737).

use std::cell::Cell;

use super::error::OpcError;

thread_local! {
    static REQUESTED: Cell<bool> = const { Cell::new(false) };
    /// Checkpoints left before the flag is raised; `None` when no countdown is armed.
    static COUNTDOWN: Cell<Option<u32>> = const { Cell::new(None) };
    /// Checkpoints passed since the last [`clear`]; lets tests prove work stopped early.
    static PASSED: Cell<u32> = const { Cell::new(0) };
}

/// Checkpoints reached since the last [`clear`].
pub fn checkpoints_seen() -> u32 {
    PASSED.with(Cell::get)
}

/// Raise the cancel flag.
pub fn request() {
    REQUESTED.with(|f| f.set(true));
}

/// Lower the flag and disarm any [`request_after`] countdown.
pub fn clear() {
    REQUESTED.with(|f| f.set(false));
    COUNTDOWN.with(|c| c.set(None));
    PASSED.with(|p| p.set(0));
}

/// Whether cancellation has been requested.
pub fn is_requested() -> bool {
    REQUESTED.with(Cell::get)
}

/// Raise the flag after `n` more checkpoints have passed (`0` cancels at the next one).
pub fn request_after(n: u32) {
    COUNTDOWN.with(|c| c.set(Some(n)));
}

/// `Err(OpcError::Aborted)` once cancellation is requested.
pub fn checkpoint() -> Result<(), OpcError> {
    PASSED.with(|p| p.set(p.get().saturating_add(1)));
    COUNTDOWN.with(|c| match c.get() {
        Some(0) => {
            c.set(None);
            request();
        }
        Some(n) => c.set(Some(n - 1)),
        None => {}
    });
    if is_requested() {
        Err(OpcError::Aborted)
    } else {
        Ok(())
    }
}
