// SPDX-License-Identifier: MIT
//! Wall clock for the few places that need today's date (two-digit-year date input, `MONTH(TODAY())`
//! conditional formats). `std::time::SystemTime::now` panics on wasm32-unknown-unknown, which aborts
//! the module and poisons the wasm-bindgen handle borrow (#604), so wasm reads the JS `Date` instead.

/// Seconds since the Unix epoch.
pub(crate) fn unix_secs() -> i64 {
    #[cfg(target_arch = "wasm32")]
    {
        (js_sys::Date::now() / 1000.0).floor() as i64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}
