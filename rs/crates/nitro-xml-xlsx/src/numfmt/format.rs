// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/numfmt/format.ts; changes listed in PROVENANCE.md.

use crate::numfmt::compile::{choose_section, compile_format, CompiledSection};
use crate::numfmt::date::{is_elapsed_only, render_date, render_elapsed_only};
use crate::numfmt::fraction::render_fraction;
use crate::numfmt::general::format_general;
use crate::numfmt::number::render_number;
use crate::numfmt::types::{
    AmpmKind, CellValue, DatePart, FormatOptions, FormattedValue, SectionKind, Token, FILL_MARK,
};

/// What Excel shows when a value does not fit its format (negative date, no matching section).
pub const OVERFLOW_TEXT: &str = "########";

/// `text` without its fill marks: each `*x` of the format shows nothing.
fn strip_fill(text: String) -> String {
    if !text.contains(FILL_MARK) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == FILL_MARK {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Repeats the first `*x` fill of `text` as often as the cell's spare width holds, as Excel does (Accounting's `$`
/// sits at the left edge, its number at the right). Further fills of the same section show nothing.
fn expand_fill(text: &str, options: &FormatOptions<'_>) -> String {
    let Some(at) = text.find(FILL_MARK) else {
        return text.to_string();
    };
    let after_mark = &text[at + FILL_MARK.len_utf8()..];
    let Some(fill) = after_mark.chars().next() else {
        return strip_fill(text.to_string());
    };
    let before = strip_fill(text[..at].to_string());
    let after = strip_fill(after_mark[fill.len_utf8()..].to_string());
    let width = options.width.unwrap_or(0.0);
    let unit = measured(&fill.to_string(), options);
    let room = width - measured(&format!("{before}{after}"), options);
    let count = if unit > 0.0 && room >= unit {
        (room / unit).floor()
    } else {
        0.0
    };
    // A cell is never wider than a few hundred characters; the cap keeps a bad `measure` from allocating without bound.
    let count = if count.is_finite() {
        count.min(4096.0) as usize
    } else {
        0
    };
    format!("{before}{}{after}", fill.to_string().repeat(count))
}

fn result(text: String, section: &CompiledSection) -> FormattedValue {
    FormattedValue::new(text, section.color.clone())
}

fn date_source(part: DatePart) -> &'static str {
    match part {
        DatePart::Min => "m",
        DatePart::Mmin => "mm",
        DatePart::Y => "y",
        DatePart::Yyyy => "yyyy",
        DatePart::E => "e",
        DatePart::G => "g",
        DatePart::B => "b",
        DatePart::Bbbb => "bbbb",
        DatePart::M => "m",
        DatePart::Mm => "mm",
        DatePart::Mmm => "mmm",
        DatePart::Mmmm => "mmmm",
        DatePart::Mmmmm => "mmmmm",
        DatePart::D => "d",
        DatePart::Dd => "dd",
        DatePart::Ddd => "ddd",
        DatePart::Dddd => "dddd",
        DatePart::H => "h",
        DatePart::Hh => "hh",
        DatePart::S => "s",
        DatePart::Ss => "ss",
    }
}

fn token_source(tok: &Token) -> String {
    match tok {
        Token::Lit(v) => strip_fill(v.clone()),
        Token::Digit(c) => c.to_string(),
        Token::Num(v) => v.clone(),
        Token::Point => ".".into(),
        Token::Comma => ",".into(),
        Token::Percent => "%".into(),
        Token::Slash => "/".into(),
        Token::Exp { plus } => {
            if *plus {
                "E+".into()
            } else {
                "E-".into()
            }
        }
        Token::General => "General".into(),
        Token::Date(part) => date_source(*part).into(),
        Token::Ampm(AmpmKind::AmPm) => "AM/PM".into(),
        Token::Ampm(AmpmKind::Upper) => "A/P".into(),
        Token::Ampm(AmpmKind::Lower) => "a/p".into(),
        Token::Subsec { digits } => format!(".{}", "0".repeat(*digits)),
        Token::Elapsed { unit, width } => unit.to_string().repeat(*width),
        Token::Text => String::new(),
    }
}

fn format_text(text: &str, section: Option<&CompiledSection>) -> FormattedValue {
    let Some(section) = section else {
        return FormattedValue::new(text, None);
    };
    let mut out = String::new();
    for tok in &section.tokens {
        if matches!(tok, Token::Text) {
            out.push_str(text);
        } else {
            out.push_str(&token_source(tok));
        }
    }
    result(out, section)
}

fn render_abs(v: f64, section: &CompiledSection, general_width: Option<f64>) -> (String, bool) {
    if let Some(plan) = &section.fraction {
        return render_fraction(v, plan);
    }
    if let Some(plan) = &section.number {
        return render_number(v, plan);
    }
    let general = format_general(v.abs(), general_width);
    let zero = general.as_str() == "0";
    // Hot path: lone General (cells_1k) — return without a second String (#30).
    if section.tokens.len() == 1 && matches!(section.tokens[0], Token::General | Token::Text) {
        return (general, zero);
    }
    let mut text = String::new();
    for tok in &section.tokens {
        if matches!(tok, Token::General | Token::Text) {
            text.push_str(&general);
        } else {
            text.push_str(&token_source(tok));
        }
    }
    (text, zero)
}

fn measured(text: &str, options: &FormatOptions<'_>) -> f64 {
    match options.measure {
        Some(measure) => measure(text),
        None => text.chars().count() as f64,
    }
}

fn hash_fill(options: &FormatOptions<'_>) -> String {
    let width = options.width.unwrap_or(0.0);
    let one = match options.measure {
        Some(measure) => measure("#"),
        None => 1.0,
    };
    let n = if one > 0.0 { width / one } else { width };
    let n = if n.is_finite() { n.floor() } else { 1.0 };
    let count = if n < 1.0 {
        1
    } else if n > usize::MAX as f64 {
        usize::MAX
    } else {
        n as usize
    };
    "#".repeat(count)
}

fn format_number(
    value: f64,
    format: &str,
    date1904: bool,
    general_width: Option<f64>,
) -> FormattedValue {
    if !value.is_finite() {
        return FormattedValue::new("#NUM!", None);
    }
    let compiled = compile_format(format);
    let Some(choice) = choose_section(&compiled, value) else {
        return FormattedValue::new(OVERFLOW_TEXT, None);
    };
    let section = &choice.section;
    if section.kind == SectionKind::Date {
        let serial = if choice.abs { value.abs() } else { value };
        if is_elapsed_only(&section.tokens) {
            let text = render_elapsed_only(serial, &section.tokens);
            let text = if serial < 0.0 {
                format!("-{text}")
            } else {
                text
            };
            return result(text, section);
        }
        return match render_date(serial, &section.tokens, date1904) {
            Some(text) => result(text, section),
            None => FormattedValue::new(OVERFLOW_TEXT, None),
        };
    }
    let (text, zero) = render_abs(value, section, general_width);
    let minus = value < 0.0 && !choice.abs && !zero;
    let text = if minus { format!("-{text}") } else { text };
    result(text, section)
}

fn fit_number(value: f64, format: &str, options: &FormatOptions<'_>) -> FormattedValue {
    let date1904 = options.date1904;
    let width = options.width.unwrap_or(0.0);
    let fits = |text: &str| measured(text, options) <= width;
    let first = format_number(value, format, date1904, None);
    // Fills take no room of their own: the text is measured without them, then they grow into what is left.
    if first.text.contains(FILL_MARK) {
        let color = first.color.clone();
        let plain = strip_fill(first.text.clone());
        if fits(&plain) {
            return FormattedValue::new(expand_fill(&first.text, options), color);
        }
        let first = FormattedValue::new(plain, color);
        return fit_overflow(value, format, options, first);
    }
    if fits(&first.text) || first.text == OVERFLOW_TEXT {
        return first;
    }
    fit_overflow(value, format, options, first)
}

/// The value does not fit `options.width` as `first`: General sheds decimals, any other code shows `#`s.
fn fit_overflow(
    value: f64,
    format: &str,
    options: &FormatOptions<'_>,
    first: FormattedValue,
) -> FormattedValue {
    let date1904 = options.date1904;
    let width = options.width.unwrap_or(0.0);
    let fits = |text: &str| measured(text, options) <= width;
    if first.text == OVERFLOW_TEXT {
        return first;
    }
    let compiled = compile_format(format);
    let choice = choose_section(&compiled, value);
    let general = choice.as_ref().is_some_and(|choice| {
        choice.section.number.is_none()
            && choice.section.fraction.is_none()
            && choice
                .section
                .tokens
                .iter()
                .any(|t| matches!(t, Token::General))
    });
    if general {
        for w in (1..=10).rev() {
            let next = format_number(value, format, date1904, Some(f64::from(w)));
            let plain = strip_fill(next.text);
            if fits(&plain) {
                return FormattedValue::new(plain, next.color);
            }
        }
    }
    let fill = hash_fill(options);
    FormattedValue::new(fill, first.color)
}

/// Formats a cell value with an Excel number format code.
///
/// Padding (`_x`) becomes one space. A fill (`*x`) is dropped, unless `options.width` is set and a number fits it:
/// then `x` is repeated over the spare width, as Excel pads Accounting. With `options.width`, numbers are fitted
/// the way Excel fits them.
pub fn format_value(
    value: &CellValue,
    format: &str,
    options: &FormatOptions<'_>,
) -> FormattedValue {
    match value {
        CellValue::Blank => FormattedValue::new("", None),
        CellValue::Bool(true) => FormattedValue::new("TRUE", None),
        CellValue::Bool(false) => FormattedValue::new("FALSE", None),
        CellValue::Text(text) => format_text(text, compile_format(format).text.as_ref()),
        CellValue::Error(error) => FormattedValue::new(error.clone(), None),
        CellValue::Number(n) => {
            if options.width.is_some() {
                fit_number(*n, format, options)
            } else {
                let shown = format_number(*n, format, options.date1904, None);
                FormattedValue::new(strip_fill(shown.text), shown.color)
            }
        }
    }
}

/// True when a number section of the format has a `*x` fill (Accounting's `* ` between the symbol and the digits).
pub fn has_fill(format: &str) -> bool {
    compile_format(format).numeric.iter().any(|section| {
        section
            .tokens
            .iter()
            .any(|t| matches!(t, Token::Lit(v) if v.contains(FILL_MARK)))
    })
}

/// True when the format shows numbers as dates or times.
pub fn is_date_format(format: &str) -> bool {
    compile_format(format).is_date
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn fit(n: f64, code: &str, width: f64) -> String {
        let measure = |t: &str| t.chars().count() as f64;
        format_value(
            &CellValue::Number(n),
            code,
            &FormatOptions {
                date1904: false,
                width: Some(width),
                measure: Some(&measure),
            },
        )
        .text
    }

    #[test]
    fn fixed_formats_hash_fill_when_too_wide() {
        // Catches: fixed (non-General) codes shrinking to scientific instead of `####` (#1170).
        let phone = "[<=9999999]###-####;(###) ###-####";
        assert_eq!(fit(2_125_551_234.0, phone, 8.0), "########");
        assert_eq!(fit(1e12, "0.00", 8.0), "########");
        assert_eq!(fit(1234567.0, "$#,##0.00", 6.0), "######");
        assert_eq!(fit(45000.0, "dddd, mmmm d, yyyy", 6.0), "######");
    }

    #[test]
    fn accounting_fill_pushes_the_symbol_left_and_the_number_right() {
        // Catches: Accounting painting `$ 1,234.50` with the symbol hugging the number (the `* ` fill dropped), and a
        // fill that is too wide for the cell leaving a fill-padded text instead of `####`.
        let accounting = r##"_("$"* #,##0.00_);_("$"* \(#,##0.00\);_("$"* "-"??_);_(@_)"##;
        let wide = fit(1234.5, accounting, 16.0);
        assert_eq!(wide, format!(" ${}1,234.50 ", " ".repeat(5)));
        assert_eq!(wide.chars().count(), 16);
        let negative = fit(-1234.5, accounting, 16.0);
        assert_eq!(negative, format!(" ${}(1,234.50)", " ".repeat(4)));
        // Exactly as wide as the text: no fill at all, never a negative repeat.
        assert_eq!(fit(1234.5, accounting, 11.0), " $1,234.50 ");
        assert_eq!(fit(1234.5, accounting, 6.0), "######");
        // No width (formula bar, copy, find): the fill shows nothing, as before.
        let plain = format_value(
            &CellValue::Number(1234.5),
            accounting,
            &FormatOptions::default(),
        );
        assert_eq!(plain.text, " $1,234.50 ");
    }

    #[test]
    fn fill_repeats_its_own_character_and_only_the_first_fill_counts() {
        // Catches: the fill always being a space, and a second `*x` in the same section doubling the padding.
        assert_eq!(fit(5.0, "*-0", 5.0), "----5");
        assert_eq!(fit(5.0, "0*.*-", 6.0), "5.....");
        assert_eq!(fit(5.0, "0*x", 1.0), "5");
    }

    #[test]
    fn general_still_shrinks() {
        // Catches: the General shrink-to-fit being lost when fixed codes hash-fill.
        assert_eq!(fit(2_125_551_234.0, "General", 8.0), "2.13E+09");
        assert_eq!(fit(1.23456789, "General", 6.0), "1.2346");
    }
}
