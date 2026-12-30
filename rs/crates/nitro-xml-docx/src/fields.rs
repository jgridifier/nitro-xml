// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/field-runs.ts and field-date.ts; changes listed in PROVENANCE.md.

pub fn field_name(instr: &str) -> String {
    instr.split_whitespace().next().unwrap_or("").to_uppercase()
}

/// Whether the page or the clock decides what a field shows: its text is worked out, never the one saved.
pub fn is_page_field(instr: &str) -> bool {
    matches!(
        field_name(instr).as_str(),
        "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "DATE" | "TIME"
    )
}

pub fn is_field_locked(run: &serde_json::Value) -> bool {
    run.get("fieldFlags")
        .and_then(|f| f.get("locked"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub fn date_picture(instr: &str) -> Option<String> {
    if let Some(idx) = instr.find("\\@") {
        let tail = instr[idx + 2..].trim();
        if tail.starts_with('"') {
            let end = tail[1..].find('"')?;
            return Some(tail[1..1 + end].to_string());
        }
        return tail.split_whitespace().next().map(|s| s.to_string());
    }
    None
}

pub fn date_field_result(
    name: &str,
    instr: &str,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> String {
    let picture = match date_picture(instr) {
        Some(p) => p,
        None if name == "DATE" => String::from("M/d/yyyy"),
        None => String::from("h:mm am/pm"),
    };
    format_word_date(year, month, day, hour, minute, &picture)
}

fn format_word_date(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    picture: &str,
) -> String {
    let h12 = hour % 12;
    let h12 = if h12 == 0 { 12 } else { h12 };
    let mut out = String::new();
    let mut i = 0usize;
    while i < picture.len() {
        let rest = &picture[i..];
        if rest.starts_with("yyyy") {
            out.push_str(&year.to_string());
            i += 4;
        } else if rest.starts_with("yy") {
            out.push_str(&format!("{:02}", year % 100));
            i += 2;
        } else if rest.starts_with("MMMM") {
            out.push_str(MONTHS[(month.clamp(1, 12) - 1) as usize]);
            i += 4;
        } else if rest.starts_with("MMM") {
            out.push_str(&MONTHS[(month.clamp(1, 12) - 1) as usize][..3]);
            i += 3;
        } else if rest.starts_with("dddd") {
            out.push_str(weekday(year, month, day));
            i += 4;
        } else if rest.starts_with("ddd") {
            out.push_str(&weekday(year, month, day)[..3]);
            i += 3;
        } else if rest.starts_with("MM") {
            out.push_str(&format!("{:02}", month));
            i += 2;
        } else if rest.starts_with("dd") {
            out.push_str(&format!("{:02}", day));
            i += 2;
        } else if rest.starts_with("HH") {
            out.push_str(&format!("{:02}", hour));
            i += 2;
        } else if rest.starts_with("hh") {
            out.push_str(&format!("{:02}", h12));
            i += 2;
        } else if rest.starts_with("mm") {
            out.push_str(&format!("{:02}", minute));
            i += 2;
        } else if rest.starts_with("am/pm") {
            out.push_str(if hour < 12 { "am" } else { "pm" });
            i += 5;
        } else if rest.starts_with("AM/PM") {
            out.push_str(if hour < 12 { "AM" } else { "PM" });
            i += 5;
        } else if rest.starts_with('M') {
            out.push_str(&month.to_string());
            i += 1;
        } else if rest.starts_with('d') {
            out.push_str(&day.to_string());
            i += 1;
        } else if rest.starts_with('H') {
            out.push_str(&hour.to_string());
            i += 1;
        } else if rest.starts_with('h') {
            out.push_str(&h12.to_string());
            i += 1;
        } else if rest.starts_with('\'') {
            let end = rest[1..].find('\'').map(|p| p + 2).unwrap_or(1);
            // clippy: literal quote in format picture
            out.push_str(&rest[1..end - 1]);
            i += end;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

const MONTHS: [&str; 12] = [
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

/// The day of the week of a date (Sakamoto's method).
fn weekday(year: i32, month: u32, day: u32) -> &'static str {
    const SHIFT: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let month = month.clamp(1, 12) as usize;
    let y = if month < 3 { year - 1 } else { year };
    let n = y + y / 4 - y / 100 + y / 400 + SHIFT[month - 1] + day as i32;
    DAYS[n.rem_euclid(7) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_picture_spells_the_month_and_the_day() {
        // Catches: Insert > Header's date (`MMMM d, yyyy`) showing "1212 30, 2026", and `AM/PM` printed as letters.
        let at = |picture: &str| format_word_date(2026, 12, 30, 15, 5, picture);
        assert_eq!(at("MMMM d, yyyy"), "December 30, 2026");
        assert_eq!(at("dddd, MMM dd"), "Wednesday, Dec 30");
        assert_eq!(at("h:mm AM/PM"), "3:05 PM");
        assert_eq!(at("MM/dd/yy"), "12/30/26");
    }
}
