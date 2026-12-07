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

/// Milliseconds on a clock that only moves forward during a run, for deadlines that cut a slice of
/// work short. `std::time::Instant::now` panics on wasm32-unknown-unknown (see above), so wasm
/// reads the JS `Date` and native code a monotonic clock.
pub(crate) fn now_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
    }
}
