// SPDX-License-Identifier: MIT
//! Home > Fill > Series...: a linear, growth or date series with an explicit step and optional stop value,
//! running down each column or along each row of the selection from its first cell.

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use crate::address::parse_range;
use crate::editor::cell_input_text;
use crate::model::{CellAddress, CellRange};
use crate::numfmt::serial_of;

use super::cells::{ensure_cell, sheet_err, write_input};
use super::fill_pattern::{
    bad, days_in_month, fmt_num, num, parse_date, refuse, req_str, req_u64, weekday, DateSeed,
    MAX_FILL_CELLS,
};
use super::host::XlsxHost;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Day,
    Weekday,
    Month,
    Year,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Linear,
    Growth,
    Date(Unit),
}

struct Spec {
    sheet: u32,
    range: CellRange,
    columns: bool,
    kind: Kind,
    step: f64,
    stop: Option<String>,
}

fn parse(args: &Value) -> Result<Spec, EditError> {
    let sheet = u32::try_from(req_u64(args, "sheet")?).map_err(|_| bad("`sheet` is too large"))?;
    let text = req_str(args, "range")?;
    let r = parse_range(text).ok_or_else(|| bad(format!("`{text}` is not a cell range")))?;
    let range = CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    };
    let columns = match req_str(args, "axis")? {
        "columns" => true,
        "rows" => false,
        other => {
            return Err(bad(format!(
                "`axis` must be \"rows\" or \"columns\", not \"{other}\""
            )))
        }
    };
    let unit = args.get("dateUnit");
    let kind = match req_str(args, "type")? {
        "linear" | "growth" if unit.is_some() => {
            return Err(bad("`dateUnit` applies to a date series only"))
        }
        "linear" => Kind::Linear,
        "growth" => Kind::Growth,
        "date" => Kind::Date(match unit.and_then(Value::as_str) {
            Some("day") => Unit::Day,
            Some("weekday") => Unit::Weekday,
            Some("month") => Unit::Month,
            Some("year") => Unit::Year,
            _ => return Err(bad(
                "`dateUnit` must be \"day\", \"weekday\", \"month\" or \"year\" for a date series",
            )),
        }),
        other => {
            return Err(bad(format!(
                "`type` must be \"linear\", \"growth\" or \"date\", not \"{other}\""
            )))
        }
    };
    let step = args
        .get("step")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite())
        .ok_or_else(|| bad("`step` must be a number"))?;
    let stop = match args.get("stop") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        _ => {
            return Err(bad(
                "`stop` must be a non-empty string, or null for no stop value",
            ))
        }
    };
    if matches!(kind, Kind::Date(_)) && (step.fract() != 0.0 || step == 0.0) {
        return Err(bad("a date series needs a whole, non-zero `step`"));
    }
    if kind == Kind::Growth && step == 0.0 {
        return Err(bad("a growth series needs a non-zero `step`"));
    }
    Ok(Spec {
        sheet,
        range,
        columns,
        kind,
        step,
        stop,
    })
}

/// The `i`-th date past `seed`, as a serial.
fn date_term(
    seed: &DateSeed,
    unit: Unit,
    step: i64,
    i: i64,
    date1904: bool,
) -> Result<f64, EditError> {
    let range_err = || {
        refuse(
            "fill_date_range",
            "The series runs past the dates a sheet can hold",
        )
    };
    match unit {
        Unit::Day => Ok(seed.serial + (step * i) as f64),
        Unit::Weekday => {
            let (mut serial, mut left) = (seed.serial, (step * i).abs());
            let dir = if step * i < 0 { -1.0 } else { 1.0 };
            while left > 0 {
                serial += dir;
                if !matches!(weekday(serial, date1904), 0 | 6) {
                    left -= 1;
                }
            }
            Ok(serial)
        }
        Unit::Month | Unit::Year => {
            let months = step * i * if unit == Unit::Year { 12 } else { 1 };
            let total = seed.year as i64 * 12 + (seed.month as i64 - 1) + months;
            let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
            if !(1900..=9999).contains(&year) {
                return Err(range_err());
            }
            let day = seed.day.min(days_in_month(year as i32, month));
            serial_of(year as i32, month, day, date1904).ok_or_else(range_err)
        }
    }
}

struct Plan {
    area: CellRange,
    cells: Vec<(u32, u32, String)>,
    styles: Vec<(u32, u32, u32)>,
}

fn plan(h: &XlsxHost, args: &Value) -> Result<Plan, EditError> {
    let spec = parse(args)?;
    let ws = h.sheet(spec.sheet).map_err(sheet_err)?;
    crate::pivot::refuse_pivot_range(ws, &spec.range)?;
    let date1904 = h.workbook.date1904;
    let (r0, r1, c0, c1) = (
        spec.range.start.row,
        spec.range.end.row,
        spec.range.start.col,
        spec.range.end.col,
    );
    let (span, lines) = if spec.columns {
        (r1 - r0 + 1, c1 - c0 + 1)
    } else {
        (c1 - c0 + 1, r1 - r0 + 1)
    };
    if span as u64 * lines as u64 > MAX_FILL_CELLS {
        return Err(refuse(
            "fill_too_large",
            "The selection is too large to fill as a series",
        ));
    }
    if span == 1 && spec.stop.is_none() {
        return Err(refuse(
            "fill_series_nothing",
            "Select more than one cell along the series, or enter a Stop value",
        ));
    }
    // Terms past the seed: the rest of the selection, or (one cell and a stop value) up to the room a fill can take.
    let max_terms = if span == 1 {
        (MAX_FILL_CELLS / lines as u64 - 1) as i64
    } else {
        span as i64 - 1
    };
    let mut plan = Plan {
        area: spec.range.clone(),
        cells: Vec::new(),
        styles: Vec::new(),
    };
    for line in 0..lines {
        let (sr, sc) = if spec.columns {
            (r0, c0 + line)
        } else {
            (r0 + line, c0)
        };
        let seed_text = cell_input_text(&h.workbook, ws, sr, sc);
        let cell_name = crate::address::format_address(&CellAddress { row: sr, col: sc });
        let not_value = |what: &str| {
            refuse(
                "fill_series_seed",
                format!("The first cell of the series ({cell_name}) is not {what}"),
            )
        };
        // One generator per series kind: term `i` (1-based) as the cell text, and a test for the stop value.
        let mut terms: Vec<String> = Vec::new();
        match spec.kind {
            Kind::Linear | Kind::Growth => {
                let seed = num(&seed_text).ok_or_else(|| not_value("a number"))?;
                let stop = match &spec.stop {
                    Some(s) => Some(
                        num(s).ok_or_else(|| bad(format!("Stop value `{s}` is not a number")))?,
                    ),
                    None => None,
                };
                let term = |i: i64| {
                    if spec.kind == Kind::Linear {
                        seed + spec.step * i as f64
                    } else {
                        seed * spec.step.powi(i as i32)
                    }
                };
                let rising = term(1) > seed;
                if stop.is_some() && term(1) == seed {
                    return Err(refuse(
                        "fill_series_stop",
                        "The series never changes, so it never reaches the Stop value",
                    ));
                }
                for i in 1..=max_terms {
                    let v = term(i);
                    if !v.is_finite() {
                        return Err(refuse(
                            "fill_series_overflow",
                            "The series grows past what a cell can hold",
                        ));
                    }
                    // A float sum that lands a hair past the stop value (0.1 steps to 0.3) still counts as reaching it.
                    let eps = 1e-9 * stop.map_or(1.0, |s| s.abs().max(1.0));
                    if stop.is_some_and(|s| if rising { v > s + eps } else { v < s - eps }) {
                        break;
                    }
                    terms.push(fmt_num(v));
                }
            }
            Kind::Date(unit) => {
                let seed = parse_date(&seed_text, date1904).ok_or_else(|| not_value("a date"))?;
                let stop = match &spec.stop {
                    Some(s) => Some(
                        parse_date(s, date1904)
                            .map(|d| d.serial)
                            .or_else(|| num(s))
                            .ok_or_else(|| bad(format!("Stop value `{s}` is not a date")))?,
                    ),
                    None => None,
                };
                let step = spec.step as i64;
                for i in 1..=max_terms {
                    let serial = date_term(&seed, unit, step, i, date1904)?;
                    if stop.is_some_and(|s| if step > 0 { serial > s } else { serial < s }) {
                        break;
                    }
                    terms.push(seed.at_serial(serial, date1904)?);
                }
            }
        }
        if span == 1 && terms.len() as i64 == max_terms {
            return Err(refuse(
                "fill_too_large",
                "The Stop value is too far away: a series fills at most a few thousand cells",
            ));
        }
        let style = ws
            .cells
            .iter()
            .find(|c| c.row == sr && c.col == sc)
            .and_then(|c| c.style_id);
        for (i, text) in terms.into_iter().enumerate() {
            let (r, c) = if spec.columns {
                (sr + 1 + i as u32, sc)
            } else {
                (sr, sc + 1 + i as u32)
            };
            plan.area.end.row = plan.area.end.row.max(r);
            plan.area.end.col = plan.area.end.col.max(c);
            if let Some(id) = style {
                plan.styles.push((r, c, id));
            }
            plan.cells.push((r, c, text));
        }
    }
    if plan.cells.is_empty() {
        return Err(refuse(
            "fill_series_nothing",
            "Nothing to fill: the first step is already past the Stop value",
        ));
    }
    Ok(plan)
}

/// The block a Series fill rewrites (the selection plus any extension), the undo scope.
pub fn series_area(h: &XlsxHost, args: &Value) -> Result<CellRange, EditError> {
    plan(h, args).map(|p| p.area)
}

pub(super) fn run(h: &mut XlsxHost, args: &Value) -> Result<(), EditError> {
    let p = plan(h, args)?;
    let sheet = parse(args)?.sheet;
    for (r, c, text) in &p.cells {
        write_input(h, sheet, *r, *c, text)?;
    }
    for (r, c, id) in &p.styles {
        let ws = h.sheet_mut(sheet).map_err(sheet_err)?;
        ensure_cell(ws, *r, *c).style_id = Some(*id);
    }
    h.dirty_sheets.insert(sheet);
    Ok(())
}
