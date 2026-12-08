// SPDX-License-Identifier: MIT
//! The Number tab of Excel's Format Cells: the format code each category and option set stands for,
//! the way back from a code to the category, and Excel's refusal of codes it cannot use.
//!
//! The codes are the ones Excel itself writes (en-US), so the built-in ids (5 to 8, 37 to 44 ...) are reused by the
//! styles writer and every other code gets the next free id of `numFmts`.

/// A Number tab category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    General,
    Number,
    Currency,
    Accounting,
    Date,
    Time,
    Percentage,
    Fraction,
    Scientific,
    Text,
    Special,
    Custom,
}

impl Category {
    pub const ALL: [Category; 12] = [
        Category::General,
        Category::Number,
        Category::Currency,
        Category::Accounting,
        Category::Date,
        Category::Time,
        Category::Percentage,
        Category::Fraction,
        Category::Scientific,
        Category::Text,
        Category::Special,
        Category::Custom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Number => "Number",
            Category::Currency => "Currency",
            Category::Accounting => "Accounting",
            Category::Date => "Date",
            Category::Time => "Time",
            Category::Percentage => "Percentage",
            Category::Fraction => "Fraction",
            Category::Scientific => "Scientific",
            Category::Text => "Text",
            Category::Special => "Special",
            Category::Custom => "Custom",
        }
    }

    pub fn from_name(name: &str) -> Option<Category> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The Type list of the category (codes), empty when it has none.
    pub fn types(self) -> &'static [&'static str] {
        match self {
            Category::Date => DATE_TYPES,
            Category::Time => TIME_TYPES,
            Category::Fraction => FRACTION_TYPES,
            Category::Special => SPECIAL_TYPES,
            _ => &[],
        }
    }
}

const DATE_TYPES: &[&str] = &[
    "m/d/yyyy",
    "dddd, mmmm d, yyyy",
    "d-mmm",
    "d-mmm-yy",
    "mmm-yy",
    "mmmm-yy",
    "mmmm d, yyyy",
    "m/d/yy h:mm AM/PM",
    "m/d",
    "m/d/yy",
    "mm-dd-yy",
    "yyyy-mm-dd",
];
const TIME_TYPES: &[&str] = &[
    "h:mm",
    "h:mm:ss",
    "h:mm AM/PM",
    "h:mm:ss AM/PM",
    "m/d/yyyy h:mm",
    "[h]:mm:ss",
    "mm:ss",
    "mm:ss.0",
];
/// Excel's en-US Special types: Zip Code, Zip Code + 4, Phone Number, Social Security Number.
const SPECIAL_TYPES: &[&str] = &[
    "00000",
    "00000-0000",
    "[<=9999999]###-####;(###) ###-####",
    "000-00-0000",
];
const FRACTION_TYPES: &[&str] = &[
    "# ?/?",
    "# ??/??",
    "# ???/???",
    "# ?/2",
    "# ?/4",
    "# ?/8",
    "# ??/16",
    "# ?/10",
    "# ??/100",
];

/// The currency symbols the dialog offers, with the code prefix Excel writes for each. `None` is "no symbol".
pub const SYMBOLS: &[(&str, &str)] = &[
    ("$", r#""$""#),
    ("\u{20ac}", "[$\u{20ac}-2]\\ "),
    ("\u{a3}", "[$\u{a3}-809]"),
    ("\u{a5}", "[$\u{a5}-411]"),
];

/// Negative number styles of Number and Currency, in Excel's order: `-1234.10`, red, `(1234.10)`, red in brackets.
pub const NEGATIVES: [&str; 4] = ["-1234.10", "1234.10 (red)", "(1234.10)", "(1234.10) (red)"];

/// Excel's cap on decimal places.
pub const MAX_DECIMALS: u8 = 30;

/// One choice in the dialog: a category with its options (options a category does not use are ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub category: Category,
    pub decimals: u8,
    pub thousands: bool,
    /// Index into [`NEGATIVES`].
    pub negative: usize,
    /// Currency symbol from [`SYMBOLS`]; `None` is no symbol.
    pub symbol: Option<String>,
    /// Index into [`Category::types`].
    pub kind: usize,
    /// The code of a Custom choice.
    pub custom: String,
}

impl Choice {
    pub fn new(category: Category) -> Self {
        Self {
            category,
            decimals: match category {
                Category::Number
                | Category::Currency
                | Category::Accounting
                | Category::Percentage
                | Category::Scientific => 2,
                _ => 0,
            },
            thousands: false,
            negative: 0,
            symbol: Some("$".into()),
            kind: 0,
            custom: String::new(),
        }
    }

    /// The format code, or why the options are not a format.
    pub fn code(&self) -> Result<String, String> {
        if self.decimals > MAX_DECIMALS {
            return Err(format!("Decimal places go up to {MAX_DECIMALS}."));
        }
        let prefix = match &self.symbol {
            Some(s) => SYMBOLS
                .iter()
                .find(|(k, _)| k == s)
                .map(|(_, p)| *p)
                .ok_or_else(|| format!("Unknown currency symbol {s}."))?,
            None => "",
        };
        let places = if self.decimals == 0 {
            String::new()
        } else {
            format!(".{}", "0".repeat(usize::from(self.decimals)))
        };
        Ok(match self.category {
            Category::General => "General".into(),
            Category::Text => "@".into(),
            Category::Custom => self.custom.clone(),
            Category::Percentage => format!("0{places}%"),
            Category::Scientific => format!("0{places}E+00"),
            Category::Date | Category::Time | Category::Fraction | Category::Special => self
                .category
                .types()
                .get(self.kind)
                .ok_or("Pick a type from the list.")?
                .to_string(),
            Category::Number | Category::Currency => {
                let thousands = self.thousands || self.category == Category::Currency;
                let prefix = if self.category == Category::Currency {
                    prefix
                } else {
                    ""
                };
                let body = format!("{prefix}{}{places}", if thousands { "#,##0" } else { "0" });
                // Excel escapes the brackets of Currency (`\(`) and not those of Number.
                let (open, close) = if prefix.is_empty() {
                    ("(", ")")
                } else {
                    ("\\(", "\\)")
                };
                match self.negative {
                    0 => body,
                    1 => format!("{body};[Red]{body}"),
                    2 => format!("{body}_);{open}{body}{close}"),
                    3 => format!("{body}_);[Red]{open}{body}{close}"),
                    _ => return Err("Pick a negative number style from the list.".into()),
                }
            }
            Category::Accounting => {
                let zero = format!("\"-\"{}", "?".repeat(usize::from(self.decimals)));
                let sym = if prefix.is_empty() {
                    String::new()
                } else {
                    prefix.to_owned()
                };
                format!(
                    "_({sym}* #,##0{places}_);_({sym}* \\(#,##0{places}\\);_({sym}* {zero}_);_(@_)"
                )
            }
        })
    }
}

/// The choice a code stands for, found by generating every choice's code: a code that none of them
/// produces is Custom.
pub fn classify(code: &str) -> Choice {
    let hit = |c: &Choice| c.code().is_ok_and(|k| k == code);
    let mut choice = Choice::new(Category::General);
    if hit(&choice) {
        return choice;
    }
    let symbols: Vec<Option<String>> = std::iter::once(None)
        .chain(SYMBOLS.iter().map(|(s, _)| Some((*s).to_owned())))
        .collect();
    for category in Category::ALL {
        if category == Category::Custom {
            continue;
        }
        choice.category = category;
        for kind in 0..category.types().len().max(1) {
            choice.kind = kind;
            for decimals in 0..=MAX_DECIMALS {
                choice.decimals = decimals;
                for thousands in [false, true] {
                    choice.thousands = thousands;
                    for negative in 0..NEGATIVES.len() {
                        choice.negative = negative;
                        for symbol in &symbols {
                            choice.symbol = symbol.clone();
                            if hit(&choice) {
                                return choice;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut custom = Choice::new(Category::Custom);
    custom.custom = code.to_owned();
    custom
}

/// How every refusal of [`validate`] starts (the edit history wraps it; the host cuts the wrapping at this text).
pub const REFUSAL_PREFIX: &str = "Microsoft Excel cannot use the number format you typed.";

/// Excel's refusal of a format code. Only what Excel definitely refuses is refused: a quote or bracket that is
/// never closed, more than four sections, or more than 255 characters. Everything else (locale, system, DBNum,
/// colour and condition brackets included) is accepted, because a code copied out of a real file must apply.
pub fn validate(code: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("{REFUSAL_PREFIX} {why}"));
    if code.chars().count() > 255 {
        return refuse("A format code is at most 255 characters.");
    }
    let cs: Vec<char> = code.chars().collect();
    let mut i = 0;
    let mut semicolons = 0;
    while i < cs.len() {
        match cs[i] {
            '"' => match cs[i + 1..].iter().position(|x| *x == '"') {
                Some(n) => i += n + 2,
                None => return refuse("A quote is not closed."),
            },
            '\\' | '_' | '*' => i += 2,
            '[' => match cs[i + 1..].iter().position(|x| *x == ']') {
                Some(n) => i += n + 2,
                None => return refuse("A bracket is not closed."),
            },
            ';' => {
                semicolons += 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if semicolons > 3 {
        return refuse("A format code has at most four sections.");
    }
    Ok(())
}

/// What Excel's Custom box does with a typed code: a letter that is no format symbol is a literal, so it is
/// escaped (`0 K` becomes `0 \K`). Quoted, escaped and bracketed text is left alone, and so is a code that
/// has nothing to escape.
pub fn escape_literals(code: &str) -> String {
    let cs: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let skip = match c {
            '"' | '[' => {
                let close = if c == '"' { '"' } else { ']' };
                cs[i + 1..].iter().position(|x| *x == close).map(|n| n + 2)
            }
            '\\' | '_' | '*' => Some(2),
            _ => None,
        };
        if let Some(n) = skip {
            out.extend(cs[i..(i + n).min(cs.len())].iter());
            i += n;
        } else if c.is_ascii_alphabetic() {
            let rest: String = cs[i..].iter().take(7).collect();
            if rest.eq_ignore_ascii_case("general") {
                out.push_str(&rest);
                i += 7;
            } else {
                if !"dmyhsebgapDMYHSEBGAP".contains(c) {
                    out.push('\\');
                }
                out.push(c);
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numfmt::{builtin_format_id, BUILTIN_NUMBER_FORMATS};

    fn with(category: Category, f: impl FnOnce(&mut Choice)) -> String {
        let mut c = Choice::new(category);
        f(&mut c);
        c.code().expect("code")
    }

    #[test]
    fn each_category_writes_the_code_excel_writes() {
        // Catches: a category writing a code Excel would not (a different negative style, a missing `_)` pad, a
        // wrong accounting zero section) so a saved file shows another format in Excel than in the dialog.
        assert_eq!(with(Category::General, |_| {}), "General");
        assert_eq!(with(Category::Number, |c| c.thousands = true), "#,##0.00");
        assert_eq!(
            with(Category::Number, |c| {
                c.decimals = 0;
                c.negative = 3;
                c.thousands = true;
            }),
            "#,##0_);[Red](#,##0)"
        );
        assert_eq!(with(Category::Number, |c| c.negative = 1), "0.00;[Red]0.00");
        assert_eq!(
            with(Category::Currency, |c| c.negative = 2),
            r##""$"#,##0.00_);\("$"#,##0.00\)"##
        );
        assert_eq!(with(Category::Currency, |c| c.symbol = None), "#,##0.00");
        assert_eq!(
            with(Category::Accounting, |_| {}),
            r##"_("$"* #,##0.00_);_("$"* \(#,##0.00\);_("$"* "-"??_);_(@_)"##
        );
        assert_eq!(
            with(Category::Accounting, |c| {
                c.decimals = 0;
                c.symbol = None;
            }),
            r##"_(* #,##0_);_(* \(#,##0\);_(* "-"_);_(@_)"##
        );
        assert_eq!(with(Category::Date, |_| {}), "m/d/yyyy");
        assert_eq!(with(Category::Time, |c| c.kind = 3), "h:mm:ss AM/PM");
        assert_eq!(with(Category::Percentage, |c| c.decimals = 1), "0.0%");
        assert_eq!(with(Category::Fraction, |c| c.kind = 4), "# ?/4");
        assert_eq!(with(Category::Scientific, |_| {}), "0.00E+00");
        assert_eq!(with(Category::Scientific, |c| c.decimals = 0), "0E+00");
        assert_eq!(with(Category::Text, |_| {}), "@");
        assert_eq!(
            with(Category::Custom, |c| c.custom = "0.0,\"K\"".into()),
            "0.0,\"K\""
        );
    }

    #[test]
    fn built_in_codes_keep_their_built_in_ids() {
        // Catches: a generated code that differs from Excel's by one character, so the writer declares a new
        // numFmt id where Excel uses its built-in one (styles.xml grows duplicates).
        let cases = [
            (Category::Number, 0, false, 0, 1),
            (Category::Number, 2, false, 0, 2),
            (Category::Number, 0, true, 0, 3),
            (Category::Number, 2, true, 0, 4),
            (Category::Number, 0, true, 2, 37),
            (Category::Number, 0, true, 3, 38),
            (Category::Number, 2, true, 2, 39),
            (Category::Number, 2, true, 3, 40),
            (Category::Currency, 0, true, 2, 5),
            (Category::Currency, 0, true, 3, 6),
            (Category::Currency, 2, true, 2, 7),
            (Category::Currency, 2, true, 3, 8),
            (Category::Percentage, 0, false, 0, 9),
            (Category::Percentage, 2, false, 0, 10),
            (Category::Scientific, 2, false, 0, 11),
        ];
        for (category, decimals, thousands, negative, id) in cases {
            let code = with(category, |c| {
                c.decimals = decimals;
                c.thousands = thousands;
                c.negative = negative;
            });
            assert_eq!(builtin_format_id(&code), Some(id), "{category:?} {code}");
        }
        let accounting = |decimals, symbol: Option<&str>| {
            with(Category::Accounting, |c| {
                c.decimals = decimals;
                c.symbol = symbol.map(str::to_owned);
            })
        };
        assert_eq!(builtin_format_id(&accounting(0, None)), Some(41));
        assert_eq!(builtin_format_id(&accounting(0, Some("$"))), Some(42));
        assert_eq!(builtin_format_id(&accounting(2, None)), Some(43));
        assert_eq!(builtin_format_id(&accounting(2, Some("$"))), Some(44));
    }

    #[test]
    fn a_code_reopens_in_the_category_that_wrote_it() {
        // Catches: reopening the dialog on a cell formatted by it showing Custom (or the wrong decimals), so
        // pressing OK again would silently change the format.
        for (category, decimals) in [
            (Category::Percentage, 1),
            (Category::Currency, 3),
            (Category::Accounting, 0),
            (Category::Scientific, 4),
        ] {
            let mut c = Choice::new(category);
            c.decimals = decimals;
            let back = classify(&c.code().unwrap());
            assert_eq!((back.category, back.decimals), (category, decimals));
        }
        let custom = classify("0.0,\"K\"");
        assert_eq!(
            (custom.category, custom.custom.as_str()),
            (Category::Custom, "0.0,\"K\"")
        );
        for (_, code) in BUILTIN_NUMBER_FORMATS {
            validate(code).unwrap_or_else(|e| panic!("{code}: {e}"));
        }
    }

    #[test]
    fn special_types_format_as_excel_does_and_reopen_on_special() {
        // Catches: the Phone Number condition `[<=9999999]` picking the wrong section (a 10-digit number shown as
        // seven digits, or a 7-digit one with an area code), or a Special code reopening as Custom.
        use crate::numfmt::{format_value, CellValue, FormatOptions};
        let fmt = |n: f64, code: &str| {
            format_value(
                &CellValue::Number(n),
                code,
                &FormatOptions {
                    date1904: false,
                    width: None,
                    measure: None,
                },
            )
            .text
        };
        let cases = [
            (12345.0, "12345"),
            (123456789.0, "12345-6789"),
            (5551234.0, "555-1234"),
            (2125551234.0, "(212) 555-1234"),
            (123456789.0, "123-45-6789"),
        ];
        for (kind, (n, want)) in [0, 1, 2, 2, 3].into_iter().zip(cases) {
            let mut c = Choice::new(Category::Special);
            c.kind = kind;
            let code = c.code().unwrap();
            assert_eq!(fmt(n, &code), want, "{code}");
            let back = classify(&code);
            assert_eq!((back.category, back.kind), (Category::Special, kind));
        }
    }

    #[test]
    fn only_what_excel_definitely_refuses_is_refused() {
        // Catches: a strict validator refusing a code Excel accepts (a code copied out of a real file would then fail
        // to apply), or letting through a code Excel reports as damaged.
        for bad in ["0.0 \"K", "[Red", "0;0;0;0;0", &"0".repeat(256)] {
            assert!(validate(bad).is_err(), "{bad:?}");
        }
        for good in [
            "",
            "0 K",
            "[Red]0.0;[Blue](0.0)",
            "[>=100]0.0,\"K\";0",
            "[$\u{20ac}-2]\\ #,##0.00",
            "[$-F800]dddd\\, mmmm dd\\, yyyy",
            "[$-409]m/d/yy h:mm AM/PM;@",
            "[DBNum1]0",
            "[$USD-409]#,##0.00",
            "[Color10]0;[<0]0",
            "yyyy-mm-dd hh:mm:ss",
            "General\" units\"",
            "0\\",
        ] {
            validate(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        }
    }

    #[test]
    fn typed_letters_become_literals_the_way_excels_custom_box_does() {
        // Catches: `0 K` refused (Excel applies it as `0 \K`), or escaping touching what is already a format symbol,
        // a quoted text, a bracket or an escape.
        assert_eq!(escape_literals("0 K"), "0 \\K");
        assert_eq!(escape_literals("0.0 km"), "0.0 \\km");
        for same in [
            "0.00E+00",
            "h:mm AM/PM",
            "[Red]0.0",
            "0 \"K\"",
            "0\\K",
            "General",
            "yyyy-mm-dd",
            "[$-F800]dddd\\, mmmm dd",
        ] {
            assert_eq!(escape_literals(same), same);
        }
    }
}
