// SPDX-License-Identifier: MIT
//! Dates of a PivotTable grouped into days, months, quarters and years (#1466), the way Excel's files hold them: the
//! smallest unit takes the date column's place, and each larger one is a field of its own after the source's columns.
//! Numbers are grouped into equal steps (`0-99`, `100-199`), which take the place of the column of numbers.
//!
//! The groups belong to the data ([`PivotCache`]), which every PivotTable made from it shares, as in Excel.

use crate::number_format::js_number_string;
use crate::numfmt::{serial_to_date, UtcDateTime};
use crate::pivot_calc::CalcField;
use crate::pivot_engine::{CacheField, PivotCache, PivotValue};
use nitro_xml_opc::small_sort::SmallSort;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// Days before each month in a leap year: a day keeps its place in every year.
const BEFORE: [u32; 12] = [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335];

/// Smallest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DateUnit {
    Days,
    Months,
    Quarters,
    Years,
}

impl DateUnit {
    pub const ALL: [Self; 4] = [Self::Days, Self::Months, Self::Quarters, Self::Years];

    /// The name in the file (`rangePr/@groupBy`) and in a command.
    pub fn name(self) -> &'static str {
        match self {
            Self::Days => "days",
            Self::Months => "months",
            Self::Quarters => "quarters",
            Self::Years => "years",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|u| u.name() == name)
    }

    /// The name Excel gives the field of a larger unit.
    fn field_name(self, base: &str) -> String {
        let word = match self {
            Self::Days => "Days",
            Self::Months => "Months",
            Self::Quarters => "Quarters",
            Self::Years => "Years",
        };
        format!("{word} ({base})")
    }

    /// The groups between "before the first day" and "after the last".
    fn labels(self, first: &UtcDateTime, last: &UtcDateTime) -> Vec<String> {
        match self {
            Self::Days => (0..12)
                .flat_map(|m| {
                    let next = BEFORE.get(m + 1).copied().unwrap_or(366);
                    (1..=next - BEFORE[m]).map(move |d| format!("{d}-{}", MONTHS[m]))
                })
                .collect(),
            Self::Months => MONTHS.map(str::to_owned).to_vec(),
            Self::Quarters => (1..=4).map(|q| format!("Qtr{q}")).collect(),
            Self::Years => (first.year..=last.year).map(|y| y.to_string()).collect(),
        }
    }

    /// The place of a day among the labels.
    fn place(self, day: &UtcDateTime, first: &UtcDateTime) -> u32 {
        let month = day.month.clamp(1, 12);
        match self {
            Self::Days => BEFORE[month as usize - 1] + day.day - 1,
            Self::Months => month - 1,
            Self::Quarters => (month - 1) / 3,
            Self::Years => (day.year - first.year).max(0) as u32,
        }
    }
}

/// A column of numbers in equal steps. An end left out is the data's own, and follows it at a refresh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberGroup {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub by: f64,
}

/// The most steps a column is cut into.
const MAX_STEPS: f64 = 10_000.0;

/// `n` without the noise of adding tenths up.
fn tidy(n: f64) -> f64 {
    let scaled = (n * 1e9).round() / 1e9;
    if (scaled - n).abs() <= n.abs() * 1e-12 {
        scaled
    } else {
        n
    }
}

impl NumberGroup {
    /// The first and the last number of the groups over data from `min` to `max`, and how many there are; the reason
    /// where there can't be any.
    pub fn steps(&self, min: f64, max: f64) -> Result<(f64, f64, usize), &'static str> {
        let (from, to) = (self.start.unwrap_or(min), self.end.unwrap_or(max));
        if !(self.by > 0.0 && self.by.is_finite()) {
            return Err("The step (By) must be a number above 0.");
        }
        if from > to {
            return Err("The number to start at must be below the one to end at.");
        }
        let n = tidy((to - from) / self.by).ceil().max(1.0);
        if n > MAX_STEPS {
            return Err("That makes too many groups. Use a larger step.");
        }
        Ok((from, to, n as usize))
    }

    /// The groups between "before the first" and "after the last". Whole numbers are cut into `1-10`, `11-20`; others
    /// into `0-0.5`, `0.5-1`. The last group takes the end itself, as in Excel.
    fn labels(&self, from: f64, to: f64, n: usize, whole: bool) -> Vec<String> {
        (0..n)
            .map(|i| {
                let first = tidy(from + self.by * i as f64);
                let next = tidy(first + self.by);
                let last = if whole && next != to {
                    next - 1.0
                } else {
                    next
                };
                if whole && last == first {
                    return js_number_string(first);
                }
                format!("{}-{}", js_number_string(first), js_number_string(last))
            })
            .collect()
    }

    /// Where a number stands: 0 before the first group, `n + 1` after the last.
    fn place(&self, x: f64, from: f64, to: f64, n: usize) -> u32 {
        if x < from {
            return 0;
        }
        if x > to {
            return n as u32 + 1;
        }
        let at = tidy((x - from) / self.by).floor() as usize;
        at.min(n - 1) as u32 + 1
    }
}

/// The least and the greatest of a column that holds nothing but numbers and gaps, and whether all are whole.
fn range_of(field: &CacheField) -> Option<(f64, f64, bool)> {
    let mut out: Option<(f64, f64, bool)> = None;
    for item in &field.items {
        let n = match item {
            PivotValue::Number(n) => *n,
            PivotValue::Blank => continue,
            _ => return None,
        };
        let whole = n.fract() == 0.0;
        out = Some(out.map_or((n, n, whole), |(a, b, w)| (a.min(n), b.max(n), w && whole)));
    }
    out
}

/// What Excel offers for a column of numbers: from its least to its greatest by a power of ten that makes about ten groups.
pub fn natural_steps(field: &CacheField) -> Option<(f64, f64, f64)> {
    let (min, max, _) = range_of(field)?;
    let range = max - min;
    let by = if range > 0.0 {
        tidy(10f64.powf(tidy(range.log10()).ceil() - 1.0))
    } else {
        1.0
    };
    Some((min, max, by))
}

/// How one column of dates or numbers is grouped.
#[derive(Debug, Clone, PartialEq)]
pub struct DateGroup {
    /// The column's name.
    pub base: String,
    /// The units of dates, smallest first. The first one's name is the column's.
    pub units: Vec<(DateUnit, String)>,
    /// The steps of a column of numbers, which has no units.
    pub steps: Option<NumberGroup>,
}

impl DateGroup {
    pub fn new(base: &str, mut units: Vec<DateUnit>) -> Self {
        units.sort_unstable();
        units.dedup();
        let name = |(i, unit): (usize, DateUnit)| {
            let name = if i == 0 {
                base.to_owned()
            } else {
                unit.field_name(base)
            };
            (unit, name)
        };
        Self {
            base: base.to_owned(),
            units: units.into_iter().enumerate().map(name).collect(),
            steps: None,
        }
    }

    pub fn of_numbers(base: &str, steps: NumberGroup) -> Self {
        Self {
            base: base.to_owned(),
            units: Vec::new(),
            steps: Some(steps),
        }
    }
}

/// A field of a cache that holds groups.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupedField {
    pub field: usize,
    pub base: usize,
    pub by: GroupedBy,
    /// The first day of the data and the day after the last; of numbers, where the groups start and end.
    pub from: f64,
    pub to: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GroupedBy {
    Unit(DateUnit),
    Steps(NumberGroup),
}

impl GroupedField {
    pub fn unit(&self) -> Option<DateUnit> {
        match self.by {
            GroupedBy::Unit(unit) => Some(unit),
            GroupedBy::Steps(_) => None,
        }
    }
}

/// The dates of a column that holds nothing but dates and gaps: its first day and its last.
fn span(field: &CacheField) -> Option<(f64, f64)> {
    let mut out: Option<(f64, f64)> = None;
    for item in &field.items {
        let day = match item {
            PivotValue::Date(n) if *n >= 1.0 => n.floor(),
            PivotValue::Blank => continue,
            _ => return None,
        };
        out = Some(out.map_or((day, day), |(a, b)| (a.min(day), b.max(day))));
    }
    out
}

/// Whether the dates of the column can be grouped.
pub fn holds_dates(field: &CacheField) -> bool {
    span(field).is_some()
}

/// The units Excel groups a date column by as it is put in rows or columns; none for less than two months of dates.
pub fn natural_units(field: &CacheField, date1904: bool) -> Vec<DateUnit> {
    let Some((from, to)) = span(field) else {
        return Vec::new();
    };
    let (a, b) = (serial_to_date(from, date1904), serial_to_date(to, date1904));
    if a.year != b.year {
        vec![DateUnit::Months, DateUnit::Quarters, DateUnit::Years]
    } else if a.month != b.month {
        vec![DateUnit::Months]
    } else {
        Vec::new()
    }
}

/// The column of numbers `raw` with its groups for items, and where they start and end.
fn in_steps(raw: &CacheField, steps: NumberGroup) -> Option<(CacheField, f64, f64)> {
    let (min, max, whole) = range_of(raw)?;
    let (from, to, n) = steps.steps(min, max).ok()?;
    let whole = whole && from.fract() == 0.0 && steps.by.fract() == 0.0;
    let text = |s: String| PivotValue::Text(s.into());
    let past = tidy(from + steps.by * n as f64);
    let mut items = vec![text(format!("<{}", js_number_string(from)))];
    items.extend(steps.labels(from, to, n, whole).into_iter().map(text));
    items.push(text(format!(">{}", js_number_string(past))));
    let place: Vec<u32> = raw
        .items
        .iter()
        .map(|v| match v {
            PivotValue::Number(x) => steps.place(*x, from, to, n),
            // A gap stands with what is before the first group, as a missing date does.
            _ => 0,
        })
        .collect();
    let field = CacheField {
        name: raw.name.clone(),
        num_fmt: raw.num_fmt.clone(),
        items,
        at: raw.at.iter().map(|x| place[*x as usize]).collect(),
        in_order: true,
    };
    Some((field, from, to))
}

impl PivotCache {
    /// The columns of the source, before the fields the groups add.
    pub fn columns(&self) -> usize {
        self.first_calc() - self.groups.iter().filter(|g| g.field != g.base).count()
    }

    /// Where the calculated fields start.
    pub fn first_calc(&self) -> usize {
        self.fields.len() - self.calcs.len()
    }

    pub fn is_calc(&self, field: usize) -> bool {
        field >= self.first_calc()
    }

    /// The same data with these calculated fields and no others. One named like a column of the data is left out.
    pub fn with_calcs(mut self, calcs: &[CalcField]) -> Self {
        self.fields.truncate(self.first_calc());
        self.calcs.clear();
        for calc in calcs {
            let name = calc.name.to_lowercase();
            if self.fields.iter().any(|f| f.name.to_lowercase() == name) {
                continue;
            }
            self.fields.push(CacheField {
                name: calc.name.clone(),
                num_fmt: "General".to_owned(),
                ..CacheField::default()
            });
            self.calcs.push(calc.clone());
        }
        self
    }

    /// The column itself where `field` shows groups of its dates.
    pub fn data(&self, field: usize) -> &CacheField {
        self.raw.get(&field).unwrap_or(&self.fields[field])
    }

    /// The same data with no groups and no calculated fields.
    pub fn ungrouped(&self) -> Self {
        let mut fields = self.fields[..self.columns()].to_vec();
        for (f, raw) in &self.raw {
            fields[*f].clone_from(raw);
        }
        Self {
            fields,
            rows: self.rows,
            ..Self::default()
        }
    }

    /// The groups this data has, as they would be asked for again.
    pub fn date_groups(&self) -> Vec<DateGroup> {
        self.raw
            .iter()
            .map(|(&base, raw)| {
                let mine = || self.groups.iter().filter(|g| g.base == base);
                let mut units: Vec<(DateUnit, String)> = mine()
                    .filter_map(|g| Some((g.unit()?, self.fields[g.field].name.clone())))
                    .collect();
                units.small_sort_by_key(|u| u.0);
                DateGroup {
                    base: raw.name.clone(),
                    units,
                    steps: mine().find_map(|g| match g.by {
                        GroupedBy::Steps(steps) => Some(steps),
                        GroupedBy::Unit(_) => None,
                    }),
                }
            })
            .collect()
    }

    /// The same data grouped by `groups`. A column that is gone, or that holds anything but dates (or numbers, where it is
    /// cut into steps), is left as it is. The calculated fields go.
    pub fn grouped(&self, groups: &[DateGroup], date1904: bool) -> Self {
        let mut out = self.ungrouped();
        for group in groups {
            let same = |f: &CacheField| f.name.to_lowercase() == group.base.to_lowercase();
            let Some(base) = out.fields.iter().position(same) else {
                continue;
            };
            let raw = out.fields[base].clone();
            if let Some(steps) = group.steps {
                if let Some((field, from, to)) = in_steps(&raw, steps) {
                    out.fields[base] = field;
                    out.groups.push(GroupedField {
                        field: base,
                        base,
                        by: GroupedBy::Steps(steps),
                        from,
                        to,
                    });
                    out.raw.insert(base, raw);
                }
                continue;
            }
            let Some((from, last)) = span(&raw).filter(|_| !group.units.is_empty()) else {
                continue;
            };
            let to = last + 1.0;
            let (first, end) = (
                serial_to_date(from, date1904),
                serial_to_date(last, date1904),
            );
            let days: Vec<Option<UtcDateTime>> = raw
                .items
                .iter()
                .map(|v| match v {
                    PivotValue::Date(n) => Some(serial_to_date(*n, date1904)),
                    _ => None,
                })
                .collect();
            let edge = |mark: &str, at: f64| {
                let d = serial_to_date(at, date1904);
                PivotValue::Text(format!("{mark}{}/{}/{}", d.month, d.day, d.year).into())
            };
            for (i, (unit, name)) in group.units.iter().enumerate() {
                let mut items = vec![edge("<", from)];
                let labels = unit.labels(&first, &end);
                items.extend(labels.into_iter().map(|l| PivotValue::Text(l.into())));
                items.push(edge(">", to));
                // A gap stands with what is before the first day, as in Excel.
                let place: Vec<u32> = days
                    .iter()
                    .map(|d| d.as_ref().map_or(0, |d| 1 + unit.place(d, &first)))
                    .collect();
                let field = CacheField {
                    name: name.clone(),
                    num_fmt: if i == 0 {
                        raw.num_fmt.clone()
                    } else {
                        "General".to_owned()
                    },
                    items,
                    at: raw.at.iter().map(|x| place[*x as usize]).collect(),
                    in_order: true,
                };
                let at = if i == 0 {
                    out.fields[base] = field;
                    base
                } else {
                    out.fields.push(field);
                    out.fields.len() - 1
                };
                out.groups.push(GroupedField {
                    field: at,
                    base,
                    by: GroupedBy::Unit(*unit),
                    from,
                    to,
                });
            }
            out.raw.insert(base, raw);
        }
        out
    }
}
