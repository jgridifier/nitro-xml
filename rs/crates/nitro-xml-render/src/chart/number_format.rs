// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/chart-number-format.ts and chart-number-format-pattern.ts; changes listed in PROVENANCE.md.

//! ECMA-376 number-format codes applied to chart axis labels: the subset the
//! upstream pptx chart renderer supports (literal text, digit placeholders,
//! thousands grouping and scaling, percent, scientific, `pos;neg;zero`).
//!
//! Ported from `chart-number-format.ts` (section split, date-code guard,
//! `formatChartNumber`) and `chart-number-format-pattern.ts` (`parsePattern`,
//! `applyPattern`). `None` means "absent, General, or beyond the subset": the
//! caller keeps its own default text, as `formatAxisValue` in
//! `chart-view-model-scale.ts` does. A section's named colour token is returned only
//! by `format_chart_number_with_color` (data labels apply it; axis text takes no section
//! colour). This is deliberately not the xlsx cell formatter.

const GENERAL: [&str; 3] = ["", "general", "@"];

fn is_placeholder(c: char) -> bool {
    matches!(c, '0' | '#' | '?')
}

/// `sections()`: split on `;` outside quotes; a backslash keeps the next char.
fn sections(code: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut i = 0;
    while i < code.len() {
        let ch = code[i];
        if ch == '"' {
            in_quotes = !in_quotes;
            cur.push(ch);
        } else if ch == '\\' {
            cur.push(ch);
            if let Some(n) = code.get(i + 1) {
                cur.push(*n);
            }
            i += 1;
        } else if ch == ';' && !in_quotes {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    out.push(cur);
    out
}

fn section_for(value: f64, parts: &[String]) -> (&str, bool) {
    if parts.len() == 1 {
        return (&parts[0], false);
    }
    if value < 0.0 {
        return (&parts[1], true);
    }
    if value == 0.0 && parts.len() > 2 {
        return (&parts[2], false);
    }
    (&parts[0], false)
}

/// `/(?:^|[^\\"])(?:yy|mm?m|dd?|hh|ss)/iu`: a date/time token not preceded by an escape or quote.
fn looks_like_date_code(code: &[char]) -> bool {
    let lower: Vec<char> = code.iter().map(|c| c.to_ascii_lowercase()).collect();
    let token_at = |i: usize| {
        let at = |k: usize| lower.get(i + k).copied();
        (at(0) == Some('y') && at(1) == Some('y'))
            || (at(0) == Some('m') && at(1) == Some('m'))
            || at(0) == Some('d')
            || (at(0) == Some('h') && at(1) == Some('h'))
            || (at(0) == Some('s') && at(1) == Some('s'))
    };
    (0..lower.len()).any(|i| token_at(i) && (i == 0 || !matches!(lower[i - 1], '\\' | '"')))
}

struct Pattern {
    prefix: String,
    suffix: String,
    int_digits: usize,
    required: usize,
    optional: usize,
    grouped: bool,
    scale: f64,
    scientific: bool,
    /// Colour of a recognised `[Red]`/`[Blue]`/... token (`NAMED_FORMAT_COLORS`).
    color: Option<&'static str>,
}

/// ECMA-376 18.8.30's fixed colour names for a section's `[Red]`/`[Blue]`/... token.
fn named_format_color(token: &str) -> Option<&'static str> {
    match token.trim().to_lowercase().as_str() {
        "black" => Some("#000000"),
        "blue" => Some("#0000FF"),
        "cyan" => Some("#00FFFF"),
        "green" => Some("#00FF00"),
        "magenta" => Some("#FF00FF"),
        "red" => Some("#FF0000"),
        "white" => Some("#FFFFFF"),
        "yellow" => Some("#FFFF00"),
        _ => None,
    }
}

/// `parsePattern`.
fn parse_pattern(code: &str) -> Option<Pattern> {
    let code: Vec<char> = code.chars().collect();
    let mut scale = 1.0f64;
    let mut scientific = false;
    let mut color: Option<&'static str> = None;
    let mut chars: Vec<(char, bool)> = Vec::new(); // (ch, literal)
    let mut in_quotes = false;
    let mut i = 0;
    while i < code.len() {
        let ch = code[i];
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if in_quotes {
            chars.push((ch, true));
        } else if ch == '\\' || ch == '*' || ch == '_' {
            let next = code.get(i + 1).copied();
            i += 1;
            if ch == '\\' {
                if let Some(n) = next {
                    chars.push((n, true));
                }
            }
        } else if ch == '%' {
            scale *= 100.0;
            chars.push((ch, true));
        } else if ch == 'E' && matches!(code.get(i + 1), Some('+') | Some('-')) {
            scientific = true;
            chars.push(('E', false));
            i += 1;
        } else if ch == '[' {
            let close = code[i..].iter().position(|c| *c == ']');
            let end = close.map_or(code.len(), |off| i + off);
            if color.is_none() {
                let token: String = code[i + 1..end].iter().collect();
                color = named_format_color(&token);
            }
            i = end;
        } else {
            chars.push((ch, false));
        }
        i += 1;
    }

    let first = chars
        .iter()
        .position(|(c, lit)| !lit && is_placeholder(*c))?;
    let mut last = first;
    for k in (first..chars.len()).rev() {
        let (c, lit) = chars[k];
        if !lit && (is_placeholder(c) || matches!(c, '.' | ',' | 'E')) {
            last = k;
            break;
        }
    }
    let numeric = &chars[first..=last];
    let prefix: String = chars[..first].iter().map(|(c, _)| *c).collect();
    let suffix: String = chars[last + 1..].iter().map(|(c, _)| *c).collect();

    let mut grouped = false;
    let (mut int_digits, mut required, mut optional) = (0, 0, 0);
    let mut after_point = false;
    let mut in_exp = false;
    for (k, &(ch, lit)) in numeric.iter().enumerate() {
        if lit {
            continue;
        }
        if ch == 'E' {
            in_exp = true;
            continue;
        }
        if in_exp {
            continue;
        }
        if ch == '.' {
            after_point = true;
            continue;
        }
        if ch == ',' {
            let next = numeric[k + 1..].iter().find(|(_, l)| !l);
            match next {
                Some(&(c, _)) if c != '.' && is_placeholder(c) => grouped = true,
                _ => scale /= 1000.0,
            }
            continue;
        }
        if !is_placeholder(ch) {
            continue;
        }
        if after_point {
            if ch == '0' {
                required += 1;
            } else {
                optional += 1;
            }
        } else if ch == '0' {
            int_digits += 1;
        }
    }
    Some(Pattern {
        prefix,
        suffix,
        int_digits,
        required,
        optional,
        grouped,
        scale,
        scientific,
        color,
    })
}

fn next_up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1)
}

/// `true` when the digits after the first `keep` kept ones are exactly `5000...`
/// (JS rounds such ties up; Rust's formatter rounds them to even).
fn is_tie(expanded: &str, keep: usize) -> bool {
    let digits = expanded.split('e').next().unwrap_or(expanded);
    let Some(dot) = digits.find('.') else {
        return false;
    };
    let tail = &digits[dot + 1..];
    let tail = tail.get(keep..).unwrap_or("");
    tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0')
}

/// JS `Number.prototype.toFixed` (`n <= 100`, `|x| < 1e21`).
fn to_fixed(x: f64, n: usize) -> String {
    let neg = x < 0.0;
    let mut a = x.abs();
    if is_tie(&format!("{:.*}", n + 40, a), n) {
        a = next_up(a);
    }
    format!("{}{:.*}", if neg { "-" } else { "" }, n, a)
}

/// JS `Number.prototype.toExponential(n)`, as `(mantissa, exponent)`.
fn to_exponential(x: f64, n: usize) -> (String, i32) {
    let x = if x == 0.0 { 0.0 } else { x };
    let neg = x < 0.0;
    let mut a = x.abs();
    if is_tie(&format!("{:.*e}", n + 40, a), n) {
        a = next_up(a);
    }
    let s = format!("{:.*e}", n, a);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    (
        format!("{}{}", if neg { "-" } else { "" }, m),
        e.parse().unwrap_or(0),
    )
}

fn group(int: &str) -> String {
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `applyPattern`.
fn apply_pattern(value: f64, p: &Pattern, force_positive: bool) -> Option<String> {
    let scaled = value * p.scale;
    let magnitude = if force_positive { scaled.abs() } else { scaled };
    let max_dec = p.required + p.optional;
    if max_dec > 100 || magnitude.abs() >= 1e21 {
        return None;
    }
    if p.scientific {
        let (mantissa, exp) = to_exponential(magnitude, max_dec);
        let sign = if exp < 0 { '-' } else { '+' };
        return Some(format!(
            "{}{mantissa}E{sign}{:02}{}",
            p.prefix,
            exp.abs(),
            p.suffix
        ));
    }
    let mut body = to_fixed(magnitude, max_dec);
    if p.optional > 0 {
        if body.contains('.') {
            body = body.trim_end_matches('0').trim_end_matches('.').to_string();
        }
        let frac_len = body.split_once('.').map_or(0, |(_, f)| f.len());
        if frac_len < p.required {
            body = to_fixed(body.parse::<f64>().ok()?, p.required);
        }
    }
    let (raw_int, frac) = match body.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (body.clone(), None),
    };
    let has_minus = raw_int.starts_with('-');
    // A body that rounds to zero never keeps its sign (JS `Number(body) !== 0`).
    let negative = has_minus && body.parse::<f64>().ok()? != 0.0;
    let mut int = raw_int.trim_start_matches('-').to_string();
    if int.len() < p.int_digits {
        int = format!("{}{int}", "0".repeat(p.int_digits - int.len()));
    }
    if p.int_digits == 0 && int == "0" && frac.is_some() {
        int.clear();
    }
    if p.grouped {
        int = group(&int);
    }
    let number = match frac {
        Some(f) => format!("{int}.{f}"),
        None => int,
    };
    Some(format!(
        "{}{}{number}{}",
        if negative { "-" } else { "" },
        p.prefix,
        p.suffix
    ))
}

/// `formatChartNumber`: format `value` with `format_code`, or `None` to keep the caller's default.
pub fn format_chart_number(value: f64, format_code: Option<&str>) -> Option<String> {
    format_chart_number_with_color(value, format_code).map(|(text, _)| text)
}

/// `formatChartNumberWithColor`: the text and the `[Red]`/`[Blue]`/... colour of the section
/// that formatted it (data labels apply it; axis text does not).
pub fn format_chart_number_with_color(
    value: f64,
    format_code: Option<&str>,
) -> Option<(String, Option<&'static str>)> {
    if !value.is_finite() {
        return None;
    }
    let code = format_code.unwrap_or("").trim();
    if GENERAL.contains(&code.to_lowercase().as_str()) {
        return None;
    }
    let chars: Vec<char> = code.chars().collect();
    if looks_like_date_code(&chars) && !chars.iter().any(|c| is_placeholder(*c)) {
        return None;
    }
    let parts = sections(&chars);
    let (section, force_positive) = section_for(value, &parts);
    let pattern = parse_pattern(section)?;
    apply_pattern(value, &pattern, force_positive).map(|text| (text, pattern.color))
}

#[cfg(test)]
mod tests {
    use super::format_chart_number as f;

    #[test]
    fn axis_codes_the_chart_fixtures_use() {
        // Catches: a percent axis drawing its cached fractions raw (0.2 for 20%), and
        // `#,##0` / `0.000` losing grouping or fixed decimals.
        assert_eq!(f(0.2, Some("0%")).as_deref(), Some("20%"));
        assert_eq!(f(1234567.0, Some("#,##0")).as_deref(), Some("1,234,567"));
        assert_eq!(f(0.5, Some("0.000")).as_deref(), Some("0.500"));
        assert_eq!(f(5.0, Some("0.0#")).as_deref(), Some("5.0"));
        assert_eq!(f(2.0, Some("\"$\"0")).as_deref(), Some("$2"));
        assert_eq!(f(3000.0, Some("0,\"K\"")).as_deref(), Some("3K"));
    }

    #[test]
    fn sections_general_and_date_codes() {
        // Catches: the negative section being formatted with its own sign twice, and
        // date / General codes being mangled instead of falling back.
        assert_eq!(f(-5.0, Some("0;(0)")).as_deref(), Some("(5)"));
        assert_eq!(f(-5.0, Some("0")).as_deref(), Some("-5"));
        assert_eq!(f(-1e-13, Some("0.00")).as_deref(), Some("0.00"));
        assert_eq!(f(1.0, Some("General")), None);
        assert_eq!(f(40000.0, Some("m/d/yy")), None);
        assert_eq!(f(0.5, Some("h:mm")), None);
    }

    #[test]
    fn half_ties_round_up_like_js_to_fixed() {
        // Catches: Rust's round-half-even printing 2 / 0.12 where JS toFixed gives 3 / 0.13.
        assert_eq!(f(2.5, Some("0")).as_deref(), Some("3"));
        assert_eq!(f(0.125, Some("0.00")).as_deref(), Some("0.13"));
        assert_eq!(f(12345.0, Some("0.00E+00")).as_deref(), Some("1.23E+04"));
    }
}
