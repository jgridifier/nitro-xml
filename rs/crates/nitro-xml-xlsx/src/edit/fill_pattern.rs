// SPDX-License-Identifier: MIT
//! What the fill handle continues from the seed cells of one line: numbers, dates, weekday and month
//! names, and text with a trailing number, each with the step between the seeds (Excel's AutoFill).
//!
//! `src` is ordered along the fill direction, so for an upward or leftward fill it runs against the
//! sheet and the step between the seeds is already the step to continue with.

use nitro_xml_opc::edit::EditError;

use crate::formula_translate::translate_formula;
use crate::numfmt::{parse_date_time_input, serial_to_date, MAX_DATE_SERIAL};

pub(super) const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub(super) fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

/// Largest filled block (cells) whose absences an undo snapshot can record.
pub(super) const MAX_FILL_CELLS: u64 = 4_096;

/// A malformed argument from the host: refused, never defaulted.
pub(super) fn bad(message: impl Into<String>) -> EditError {
    EditError::refused("fill_bad_argument", message)
}

pub(super) fn req_str<'a>(args: &'a serde_json::Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| bad(format!("`{key}` must be a string")))
}

pub(super) fn req_u64(args: &serde_json::Value, key: &str) -> Result<u64, EditError> {
    args.get(key)
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| bad(format!("`{key}` must be a non-negative integer")))
}

pub(super) fn num(s: &str) -> Option<f64> {
    if s.is_empty() || s.starts_with('=') {
        return None;
    }
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(super) fn fmt_num(n: f64) -> String {
    if n.abs() >= 1e15 {
        return format!("{n}");
    }
    let s = format!("{:.10}", n);
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// "Item 007" -> ("Item ", 7, 3 digits).
fn split_tail(s: &str) -> Option<(&str, i64, usize)> {
    let cut = s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let digits = &s[cut..];
    if digits.is_empty() || digits.len() > 15 || s.starts_with('=') || num(s).is_some() {
        return None;
    }
    Some((&s[..cut], digits.parse().ok()?, digits.len()))
}

/// How a name was written: index in its list, `Some(true)` when it is the three-letter form, `None`
/// when both forms read the same ("May"), and whether it was upper-case.
fn name_index(list: &[&str], s: &str) -> Option<(usize, Option<bool>, bool)> {
    let l = s.to_lowercase();
    list.iter().enumerate().find_map(|(i, n)| {
        let n = n.to_lowercase();
        let upper = s.chars().all(|c| !c.is_lowercase());
        if l == n {
            Some((i, (n.len() != 3).then_some(false), upper))
        } else if l.len() == 3 && n.starts_with(&l) {
            Some((i, Some(true), upper))
        } else {
            None
        }
    })
}

/// "Qtr 3" -> (prefix "Qtr ", zero-based quarter 2). Prefix is Q, Qtr or Quarter in any case, then optional spaces.
fn quarter(s: &str) -> Option<(&str, i64)> {
    let (head, digit) = s.split_at(s.len().checked_sub(1)?);
    let d = digit.parse::<i64>().ok().filter(|d| (1..=4).contains(d))?;
    let word = head.trim_end_matches(' ').to_lowercase();
    matches!(word.as_str(), "q" | "qtr" | "quarter").then_some((head, d - 1))
}

/// "2nd Period" -> (2, "nd", " Period"); the rest after the suffix must start a new word or be empty.
fn ordinal(s: &str) -> Option<(i64, &str, &str)> {
    let cut = s.find(|c: char| !c.is_ascii_digit())?;
    if cut == 0 || cut > 15 {
        return None;
    }
    let n: i64 = s[..cut].parse().ok()?;
    let suffix = s.get(cut..cut + 2)?;
    if !suffix.eq_ignore_ascii_case(ordinal_suffix(n)) {
        return None;
    }
    let rest = &s[cut + 2..];
    (rest.is_empty() || rest.starts_with(' ')).then_some((n, suffix, rest))
}

fn ordinal_suffix(n: i64) -> &'static str {
    match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}

fn cased(name: &str, short: bool, upper: bool) -> String {
    let n = if short { &name[..3] } else { name };
    if upper {
        n.to_uppercase()
    } else {
        n.to_owned()
    }
}

/// A date typed as numbers (`1/31/2024`, `2024-01-31`): the separator and order are kept when it is continued.
#[derive(Clone, Copy)]
pub(super) struct DateSeed {
    pub serial: f64,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    sep: char,
    iso: bool,
}

pub(super) fn parse_date(s: &str, date1904: bool) -> Option<DateSeed> {
    let sep = if s.contains('/') { '/' } else { '-' };
    let parts: Vec<&str> = s.split(sep).collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let value = parse_date_time_input(s, date1904)?.value;
    if value.fract() != 0.0 || value < 1.0 {
        return None;
    }
    let d = serial_to_date(value, date1904);
    Some(DateSeed {
        serial: value,
        year: d.year,
        month: d.month,
        day: d.day,
        sep,
        iso: parts[0].len() == 4,
    })
}

impl DateSeed {
    pub(super) fn text(&self, year: i32, month: u32, day: u32) -> String {
        if self.iso {
            format!("{year:04}{0}{month:02}{0}{day:02}", self.sep)
        } else {
            format!("{month}{0}{day}{0}{year}", self.sep)
        }
    }

    /// The date `serial` days on the calendar, written like this seed.
    pub(super) fn at_serial(&self, serial: f64, date1904: bool) -> Result<String, EditError> {
        let min = if date1904 { 0.0 } else { 1.0 };
        if serial < min || serial > MAX_DATE_SERIAL {
            return Err(refuse(
                "fill_date_range",
                "The series runs past the dates a sheet can hold",
            ));
        }
        let d = serial_to_date(serial, date1904);
        Ok(self.text(d.year, d.month, d.day))
    }

    /// The date `months` calendar months on; a day the month lacks falls on its last day.
    pub(super) fn at_months(&self, months: i64, month_end: bool) -> Result<String, EditError> {
        let total = self.year as i64 * 12 + (self.month as i64 - 1) + months;
        let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
        if !(1900..=9999).contains(&year) {
            return Err(refuse(
                "fill_date_range",
                "The series runs past the dates a sheet can hold",
            ));
        }
        let last = days_in_month(year as i32, month);
        let day = if month_end { last } else { self.day.min(last) };
        Ok(self.text(year as i32, month, day))
    }

    fn month_index(&self) -> i64 {
        self.year as i64 * 12 + self.month as i64 - 1
    }

    fn is_month_end(&self) -> bool {
        self.day == days_in_month(self.year, self.month)
    }
}

pub(super) fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// 0 = Sunday, from a serial (the 1900 system counts 1900-01-01 as a Sunday).
pub(super) fn weekday(serial: f64, date1904: bool) -> i64 {
    let n = serial.floor() as i64;
    (if date1904 { n + 5 } else { n - 1 }).rem_euclid(7)
}

/// Calendar dates (two or more seeds): a constant step in months when the seeds share a day of the
/// month or are all month-ends (`1/31`, `2/28` step by month), else a constant step in days.
fn date_line(
    seeds: &[DateSeed],
    n: usize,
    dir: i32,
    date1904: bool,
) -> Result<Vec<String>, EditError> {
    let k = seeds.len();
    let last = seeds[k - 1];
    if k == 1 {
        return (1..=n as i64)
            .map(|i| last.at_serial(last.serial + (dir as i64 * i) as f64, date1904))
            .collect();
    }
    let months = last.month_index() - seeds[k - 2].month_index();
    let monthly = months != 0
        && seeds.windows(2).all(|w| {
            w[1].month_index() - w[0].month_index() == months
                && (w[0].day == w[1].day || (w[0].is_month_end() && w[1].is_month_end()))
        });
    if monthly {
        let end =
            seeds.iter().all(DateSeed::is_month_end) && !seeds.iter().all(|s| s.day == last.day);
        return (1..=n as i64)
            .map(|i| last.at_months(months * i, end))
            .collect();
    }
    let step = last.serial - seeds[k - 2].serial;
    if seeds.windows(2).all(|w| w[1].serial - w[0].serial == step) {
        return (1..=n as i64)
            .map(|i| last.at_serial(last.serial + step * i as f64, date1904))
            .collect();
    }
    Ok(Vec::new())
}

/// Text for the `n` cells past the end of `src` (ordered along the fill direction).
/// `dir` is +1 / -1 along the axis; `vertical` picks which axis formulas translate on.
pub fn fill_line(
    src: &[String],
    n: usize,
    dir: i32,
    vertical: bool,
    date1904: bool,
) -> Result<Vec<String>, EditError> {
    let k = src.len();
    if k == 0 {
        return Ok(vec![String::new(); n]);
    }
    // Numeric series (two or more numbers with a constant step).
    let nums: Vec<f64> = src.iter().filter_map(|s| num(s)).collect();
    if k >= 2 && nums.len() == k {
        let step = (nums[k - 1] - nums[0]) / (k - 1) as f64;
        let linear = nums.windows(2).all(|w| (w[1] - w[0] - step).abs() < 1e-9);
        if linear {
            return Ok((1..=n)
                .map(|i| fmt_num(nums[k - 1] + step * i as f64))
                .collect());
        }
    }
    // Three or more numbers that are not evenly spaced: Excel fills the least-squares linear trend.
    if k >= 3 && nums.len() == k {
        let (kf, mean_x) = (k as f64, (k as f64 - 1.0) / 2.0);
        let mean_y = nums.iter().sum::<f64>() / kf;
        let (mut sxy, mut sxx) = (0.0, 0.0);
        for (i, y) in nums.iter().enumerate() {
            sxy += (i as f64 - mean_x) * (y - mean_y);
            sxx += (i as f64 - mean_x) * (i as f64 - mean_x);
        }
        let slope = sxy / sxx;
        let intercept = mean_y - slope * mean_x;
        return Ok((0..n)
            .map(|i| fmt_num(intercept + slope * (k + i) as f64))
            .collect());
    }
    // Dates.
    let dates: Vec<DateSeed> = src.iter().filter_map(|s| parse_date(s, date1904)).collect();
    if dates.len() == k {
        let out = date_line(&dates, n, dir, date1904)?;
        if !out.is_empty() {
            return Ok(out);
        }
    }
    // Weekday / month names: the step between the seeds, round the list.
    for list in [&DAYS[..], &MONTHS[..]] {
        let hits: Vec<_> = src.iter().filter_map(|s| name_index(list, s)).collect();
        if hits.len() != k {
            continue;
        }
        let len = list.len() as i64;
        let forms: Vec<bool> = hits.iter().filter_map(|h| h.1).collect();
        if forms.iter().any(|f| *f != forms[0]) {
            continue;
        }
        let step = if k == 1 {
            dir as i64
        } else {
            (hits[1].0 as i64 - hits[0].0 as i64).rem_euclid(len)
        };
        if !hits
            .windows(2)
            .all(|w| (w[1].0 as i64 - w[0].0 as i64).rem_euclid(len) == step)
        {
            continue;
        }
        let (idx, _, upper) = hits[k - 1];
        let short = forms.first().copied().unwrap_or(false);
        return Ok((1..=n as i64)
            .map(|i| {
                cased(
                    list[(idx as i64 + step * i).rem_euclid(len) as usize],
                    short,
                    upper,
                )
            })
            .collect());
    }
    // Quarters: Q, Qtr or Quarter + 1..4 go round a four-item cycle (Q3 -> Q4, Q1, Q2).
    let quarters: Vec<_> = src.iter().filter_map(|s| quarter(s)).collect();
    if quarters.len() == k && quarters.iter().all(|q| q.0 == quarters[0].0) {
        let step = if k == 1 {
            dir as i64
        } else {
            (quarters[1].1 - quarters[0].1).rem_euclid(4)
        };
        if quarters
            .windows(2)
            .all(|w| (w[1].1 - w[0].1).rem_euclid(4) == step)
        {
            let (prefix, idx) = (quarters[0].0, quarters[k - 1].1);
            return Ok((1..=n as i64)
                .map(|i| format!("{prefix}{}", (idx + step * i).rem_euclid(4) + 1))
                .collect());
        }
    }
    // Ordinals ("1st Period" -> "2nd Period", "3rd Period"): the suffix follows the number.
    let ords: Vec<_> = src.iter().filter_map(|s| ordinal(s)).collect();
    if ords.len() == k && ords.iter().all(|o| o.2 == ords[0].2) {
        let step = if k == 1 {
            dir as i64
        } else {
            (ords[k - 1].0 - ords[0].0) / (k as i64 - 1)
        };
        if ords.windows(2).all(|w| w[1].0 - w[0].0 == step) {
            let (last, rest) = (ords[k - 1].0, ords[0].2);
            return Ok((1..=n as i64)
                .map(|i| {
                    let v = (last + step * i).max(0);
                    format!("{v}{}{rest}", ordinal_suffix(v))
                })
                .collect());
        }
    }
    // Text + trailing number ("Item 1"), step 1 for a lone cell else the constant difference.
    let tails: Vec<_> = src.iter().filter_map(|s| split_tail(s)).collect();
    if tails.len() == k && tails.iter().all(|t| t.0 == tails[0].0) {
        let step = if k == 1 {
            dir as i64
        } else {
            (tails[k - 1].1 - tails[0].1) / (k as i64 - 1)
        };
        let linear = tails.windows(2).all(|w| w[1].1 - w[0].1 == step);
        if linear {
            let (prefix, last, width) = (tails[0].0, tails[k - 1].1, tails[k - 1].2);
            let pad = if tails[k - 1].2 > 1
                && src[k - 1].ends_with(&format!("{:0w$}", last, w = width))
            {
                width
            } else {
                0
            };
            return Ok((1..=n as i64)
                .map(|i| format!("{prefix}{:0w$}", (last + step * i).max(0), w = pad))
                .collect());
        }
    }
    Ok(copy_line(src, n, dir, vertical))
}

/// Copy the block cyclically (Fill Down / Right, no series); formulas move with the cell.
pub fn copy_line(src: &[String], n: usize, dir: i32, vertical: bool) -> Vec<String> {
    let k = src.len();
    if k == 0 {
        return vec![String::new(); n];
    }
    (0..n)
        .map(|i| {
            let off = k + i;
            let s = &src[off % k];
            if s.starts_with('=') {
                let d = dir * (off - off % k) as i32;
                let (dr, dc) = if vertical { (d, 0) } else { (0, d) };
                translate_formula(s, dr, dc)
            } else {
                s.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &[&str], n: usize, dir: i32) -> Vec<String> {
        let src: Vec<String> = src.iter().map(|s| s.to_string()).collect();
        fill_line(&src, n, dir, true, false).unwrap()
    }

    #[test]
    fn catches_two_name_seeds_repeating_instead_of_continuing_with_their_step() {
        // Catches: Mon, Tue filling Mon, Tue, Mon, Tue (and Jan, Mar not stepping by two).
        assert_eq!(run(&["Mon", "Tue"], 3, 1), ["Wed", "Thu", "Fri"]);
        assert_eq!(run(&["Mon", "Wed"], 2, 1), ["Fri", "Sun"]);
        assert_eq!(run(&["Monday", "Tuesday"], 2, 1), ["Wednesday", "Thursday"]);
        assert_eq!(run(&["Jan", "Feb"], 2, 1), ["Mar", "Apr"]);
        assert_eq!(run(&["Jan", "Mar"], 2, 1), ["May", "Jul"]);
        assert_eq!(run(&["Nov", "Dec"], 2, 1), ["Jan", "Feb"]);
        // Fill upward: the seeds arrive bottom-up, so Mon, Tue (Tue is the lower cell) continues Sun, Sat.
        assert_eq!(run(&["Tue", "Mon"], 2, -1), ["Sun", "Sat"]);
        // "May" reads as the short and the long form: the neighbour decides.
        assert_eq!(run(&["Apr", "May"], 2, 1), ["Jun", "Jul"]);
        assert_eq!(run(&["April", "May"], 1, 1), ["June"]);
    }

    #[test]
    fn catches_text_with_number_ignoring_the_step_between_two_seeds() {
        // Catches: Item 1, Item 3 not stepping by two, or unrelated seeds being guessed into a series.
        // Quarters wrap (Microsoft: Qtr3 / Q3 / Quarter3 -> Qtr4, Qtr1, Qtr2); other text + number does not.
        assert_eq!(run(&["Q1", "Q2"], 3, 1), ["Q3", "Q4", "Q1"]);
        assert_eq!(run(&["Q3"], 3, 1), ["Q4", "Q1", "Q2"]);
        assert_eq!(run(&["qtr 3"], 2, 1), ["qtr 4", "qtr 1"]);
        assert_eq!(run(&["Quarter2"], 1, -1), ["Quarter1"]);
        assert_eq!(run(&["Q2", "Q1"], 2, 1), ["Q4", "Q3"]);
        assert_eq!(run(&["Product 1"], 2, 1), ["Product 2", "Product 3"]);
        assert_eq!(run(&["Item 1", "Item 3"], 2, 1), ["Item 5", "Item 7"]);
        assert_eq!(run(&["10", "20"], 2, 1), ["30", "40"]);
        assert_eq!(run(&["Item 4", "Item 3"], 2, 1), ["Item 2", "Item 1"]);
        // Unrelated seeds are copied, not guessed at.
        assert_eq!(run(&["Item 1", "Row 2"], 2, 1), ["Item 1", "Row 2"]);
        assert_eq!(run(&["Mon", "Jan"], 2, 1), ["Mon", "Jan"]);
    }

    #[test]
    fn catches_dates_read_as_text_with_a_year_number() {
        // Catches: 1/31/2024 stepping its year (text + trailing number), or month-end seeds stepping by days.
        assert_eq!(run(&["1/31/2024"], 2, 1), ["2/1/2024", "2/2/2024"]);
        assert_eq!(
            run(&["1/1/2024", "1/8/2024"], 2, 1),
            ["1/15/2024", "1/22/2024"]
        );
        // Same day of the month: step by month.
        assert_eq!(
            run(&["1/15/2024", "2/15/2024"], 2, 1),
            ["3/15/2024", "4/15/2024"]
        );
        // Month-ends: by month, landing on each month's last day.
        assert_eq!(
            run(&["1/31/2023", "2/28/2023"], 3, 1),
            ["3/31/2023", "4/30/2023", "5/31/2023"]
        );
        assert_eq!(run(&["2024-01-01", "2024-01-02"], 1, 1), ["2024-01-03"]);
        assert_eq!(run(&["1/8/2024", "1/1/2024"], 1, 1), ["12/25/2023"]);
    }

    #[test]
    fn catches_uneven_numeric_seeds_copied_instead_of_following_the_trend() {
        // Catches: 1, 3, 4 being copied (1, 3, 4, 1, 3, 4) instead of Excel's best-fit line 5.67, 7.17, 8.67.
        let got = run(&["1", "3", "4"], 3, 1);
        let want = [17.0 / 3.0, 43.0 / 6.0, 26.0 / 3.0];
        for (g, w) in got.iter().zip(want) {
            assert!((g.parse::<f64>().unwrap() - w).abs() < 1e-9, "{g} vs {w}");
        }
        // Evenly spaced seeds keep the exact step.
        assert_eq!(run(&["2", "4", "6"], 2, 1), ["8", "10"]);
    }

    #[test]
    fn catches_ordinals_keeping_the_first_suffix() {
        // Catches: 1st Period filling 2st Period, 3st Period (or copying), and 11th/12th/13th taking st/nd/rd.
        assert_eq!(run(&["1st Period"], 2, 1), ["2nd Period", "3rd Period"]);
        assert_eq!(run(&["9th"], 4, 1), ["10th", "11th", "12th", "13th"]);
        assert_eq!(run(&["20th", "21st"], 2, 1), ["22nd", "23rd"]);
    }

    #[test]
    fn catches_a_series_running_past_the_last_date_instead_of_refusing() {
        // Catches: a date series past 9999-12-31 wrapping or writing garbage instead of an EditError.
        let src = vec!["12/31/9999".to_string()];
        let err = fill_line(&src, 1, 1, true, false).unwrap_err();
        assert_eq!(err.kind(), "fill_date_range");
    }
}
