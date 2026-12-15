// SPDX-License-Identifier: MIT
//! Wall clock for the few places that need today's date (two-digit-year date input, `MONTH(TODAY())`
//! conditional formats). `std::time::SystemTime::now` panics on wasm32-unknown-unknown, which aborts
//! the module and poisons the wasm-bindgen handle borrow (#604), so wasm reads the JS `Date` instead.

use std::cell::Cell;

thread_local! {
    /// Local wall-clock seconds a harness or test pinned on this thread; `None` reads the live clock.
    static PINNED_LOCAL_SECS: Cell<Option<i64>> = const { Cell::new(None) };
}

/// A clock pinned on the current thread until this is dropped. The product never pins: `NOW`, `TODAY`
/// and Ctrl+; read the live clock. The parity and test harnesses pin so their expected values do not
/// move with the day.
#[must_use = "the clock is live again as soon as the pin is dropped"]
pub struct ClockPin {
    previous: Option<i64>,
}

impl Drop for ClockPin {
    fn drop(&mut self) {
        PINNED_LOCAL_SECS.with(|pinned| pinned.set(self.previous));
    }
}

/// Pin this thread's wall clock to `local_secs` (seconds since the epoch on the local clock).
pub fn pin_clock(local_secs: i64) -> ClockPin {
    let previous = PINNED_LOCAL_SECS.with(|pinned| pinned.replace(Some(local_secs)));
    ClockPin { previous }
}

/// Pin to the harness clock the parity gates share with the reference engine (2026-10-03 12:00).
pub fn pin_harness_clock() -> ClockPin {
    let serial = crate::formula::fns::pinned_now_serial(false);
    pin_clock(((serial - EPOCH_SERIAL_1900) * 86_400.0).round() as i64)
}

/// Serial of 1970-01-01 in the 1900 date system; the 1904 system is 1,462 days behind.
const EPOCH_SERIAL_1900: f64 = 25_569.0;

/// The serial `NOW()` returns: the local wall clock as a date-time serial in the workbook's date system.
pub(crate) fn now_serial(date1904: bool) -> f64 {
    let epoch = if date1904 {
        EPOCH_SERIAL_1900 - 1_462.0
    } else {
        EPOCH_SERIAL_1900
    };
    epoch + local_secs() as f64 / 86_400.0
}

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

/// Seconds since the Unix epoch on the person's own wall clock (what Ctrl+; and Ctrl+Shift+: show). wasm reads
/// the JS `Date` time-zone offset; native code has no portable zone lookup and uses UTC.
pub(crate) fn local_secs() -> i64 {
    if let Some(pinned) = PINNED_LOCAL_SECS.with(Cell::get) {
        return pinned;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let offset_minutes = js_sys::Date::new_0().get_timezone_offset();
        unix_secs() - (offset_minutes as i64) * 60
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        unix_secs()
    }
}

/// `m/d/yyyy` for a local time in seconds since the epoch: the text Ctrl+; puts in a cell.
pub fn date_text(local_secs: i64) -> String {
    let days = local_secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe as i64 + era * 400 + i64::from(month <= 2);
    format!("{month}/{day}/{year}")
}

/// `h:mm AM/PM` for a local time in seconds since the epoch: the text Ctrl+Shift+: puts in a cell.
pub fn time_text(local_secs: i64) -> String {
    let minutes = local_secs.rem_euclid(86_400) / 60;
    let (hour, minute) = (minutes / 60, minutes % 60);
    let twelve = match hour % 12 {
        0 => 12,
        h => h,
    };
    let suffix = if hour < 12 { "AM" } else { "PM" };
    format!("{twelve}:{minute:02} {suffix}")
}

/// Today's date as Ctrl+; enters it.
pub fn current_date_text() -> String {
    date_text(local_secs())
}

/// The current time as Ctrl+Shift+: enters it.
pub fn current_time_text() -> String {
    time_text(local_secs())
}
