// SPDX-License-Identifier: MIT
//! Dates of a PivotTable grouped into days, months, quarters and years (#1466), the way Excel's files hold them: the
//! smallest unit takes the date column's place, and each larger one is a field of its own after the source's columns.
//!
//! The groups belong to the data ([`PivotCache`]), which every PivotTable made from it shares, as in Excel.

use crate::numfmt::{serial_to_date, UtcDateTime};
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

/// How one date column is grouped.
#[derive(Debug, Clone, PartialEq)]
pub struct DateGroup {
    /// The column's name.
    pub base: String,
    /// The units, smallest first. The first one's name is the column's.
    pub units: Vec<(DateUnit, String)>,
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
        }
    }
}

/// A field of a cache that holds groups of dates.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupedField {
    pub field: usize,
    pub base: usize,
    pub unit: DateUnit,
    /// The first day of the data, and the day after the last.
    pub from: f64,
    pub to: f64,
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

impl PivotCache {
    /// The columns of the source, before the fields the groups add.
    pub fn columns(&self) -> usize {
        self.fields.len() - self.groups.iter().filter(|g| g.field != g.base).count()
    }

    /// The column itself where `field` shows groups of its dates.
    pub fn data(&self, field: usize) -> &CacheField {
        self.raw.get(&field).unwrap_or(&self.fields[field])
    }

    /// The same data with no groups.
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
                let mut units: Vec<(DateUnit, String)> = (self.groups.iter())
                    .filter(|g| g.base == base)
                    .map(|g| (g.unit, self.fields[g.field].name.clone()))
                    .collect();
                units.small_sort_by_key(|u| u.0);
                DateGroup {
                    base: raw.name.clone(),
                    units,
                }
            })
            .collect()
    }

    /// The same data grouped by `groups`. A column that is gone, or that holds anything but dates, is left as it is.
    pub fn grouped(&self, groups: &[DateGroup], date1904: bool) -> Self {
        let mut out = self.ungrouped();
        for group in groups {
            let same = |f: &CacheField| f.name.to_lowercase() == group.base.to_lowercase();
            let Some(base) = out.fields.iter().position(same) else {
                continue;
            };
            let raw = out.fields[base].clone();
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
                    unit: *unit,
                    from,
                    to,
                });
            }
            out.raw.insert(base, raw);
        }
        out
    }
}
