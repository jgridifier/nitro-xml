// SPDX-License-Identifier: MIT
//! Insert > Sparklines and the Sparkline tab (#1466): `insertSparklines`, `setSparklines` and `clearSparklines`.
//!
//! A sheet's groups are written back from the model once an edit changed them ([`XlsxHost::spark_authored`]): the sheet's
//! `extLst` keeps its other extensions, and its `x14:sparklineGroups` is replaced. An undo step carries the groups as that
//! same XML, so what is saved and what is undone cannot differ.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use super::cells::host_mut;
use super::host::XlsxHost;
use super::sheet_refs::quote_sheet;
use crate::address::{format_range, parse_range, MAX_COL, MAX_ROW};
use crate::formula_translate::translate_formula;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, Color, Sparkline, SparklineGroup};
use crate::sparklines::{read_sparkline_groups, NS_X14, NS_XM};
use crate::write::fragments::direct_child_xml;
use crate::write::style_xml::color_xml;
use crate::write::xml_out::escape_text;

/// The `uri` of the worksheet extension that holds sparklines.
const EXT_URI: &str = "{05C60535-1F16-4fd2-B633-F4F36F0B64E0}";

/// Codes of the refusals these commands raise; the code leads the message (`code: message`).
pub const SPARKLINE_REFUSAL_CODES: &[&str] = &[
    "sparkline_invalid",
    "sparkline_data_range",
    "sparkline_location",
    "sparkline_not_found",
];

/// The most sparklines one command makes (a location over whole columns is a slip).
const MAX_SPARKLINES: usize = 10_000;

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

/// The groups as `x14:sparklineGroups` (empty for none).
pub fn groups_xml(groups: &[SparklineGroup]) -> String {
    if groups.is_empty() {
        return String::new();
    }
    let mut out = format!("<x14:sparklineGroups xmlns:x14=\"{NS_X14}\" xmlns:xm=\"{NS_XM}\">");
    for g in groups {
        out.push_str("<x14:sparklineGroup");
        for (name, value) in [("manualMax", g.manual_max), ("manualMin", g.manual_min)] {
            if let Some(v) = value {
                out.push_str(&format!(" {name}=\"{v}\""));
            }
        }
        // Written only where it differs from what an absent attribute means.
        if g.line_weight != 0.75 {
            out.push_str(&format!(" lineWeight=\"{}\"", g.line_weight));
        }
        for (name, value, absent) in [
            ("type", &g.type_, "line"),
            ("displayEmptyCellsAs", &g.display_empty_cells_as, "zero"),
            ("minAxisType", &g.min_axis_type, "individual"),
            ("maxAxisType", &g.max_axis_type, "individual"),
        ] {
            if value != absent {
                out.push_str(&format!(" {name}=\"{value}\""));
            }
        }
        for (name, on) in [
            ("dateAxis", g.date_axis),
            ("markers", g.markers),
            ("high", g.high),
            ("low", g.low),
            ("first", g.first),
            ("last", g.last),
            ("negative", g.negative),
            ("displayXAxis", g.display_x_axis),
            ("displayHidden", g.display_hidden),
            ("rightToLeft", g.right_to_left),
        ] {
            if on {
                out.push_str(&format!(" {name}=\"1\""));
            }
        }
        out.push('>');
        for (name, color) in [
            ("x14:colorSeries", &g.color_series),
            ("x14:colorNegative", &g.color_negative),
            ("x14:colorAxis", &g.color_axis),
            ("x14:colorMarkers", &g.color_markers),
            ("x14:colorFirst", &g.color_first),
            ("x14:colorLast", &g.color_last),
            ("x14:colorHigh", &g.color_high),
            ("x14:colorLow", &g.color_low),
        ] {
            out.push_str(&color_xml(color.as_ref(), name));
        }
        if let Some(f) = &g.date_formula {
            out.push_str(&format!("<xm:f>{}</xm:f>", escape_text(f)));
        }
        out.push_str("<x14:sparklines>");
        for line in &g.sparklines {
            out.push_str("<x14:sparkline>");
            if let Some(f) = &line.formula {
                out.push_str(&format!("<xm:f>{}</xm:f>", escape_text(f)));
            }
            out.push_str(&format!(
                "<xm:sqref>{}</xm:sqref></x14:sparkline>",
                format_range(&line.host)
            ));
        }
        out.push_str("</x14:sparklines></x14:sparklineGroup>");
    }
    out.push_str("</x14:sparklineGroups>");
    out
}

/// A sheet's groups for an undo step, and back.
pub(crate) fn to_snap(sheet: &ActiveWorksheet) -> Value {
    json!(groups_xml(&sheet.sparkline_groups))
}

pub(crate) fn from_snap(v: &Value) -> Result<Vec<SparklineGroup>, String> {
    match v.as_str() {
        Some("") => Ok(Vec::new()),
        Some(xml) => Ok(read_sparkline_groups(&[xml.to_owned()])),
        None => Err("snapshot sparklines is not text".to_owned()),
    }
}

/// The carried `extLst` without its sparklines (`None` when nothing else is in it).
pub(crate) fn without_sparklines(ext_lst: &str) -> Option<String> {
    without_ext(ext_lst, "sparklineGroups")
}

/// The carried `extLst` without the extensions that hold the element `named` (`None` when nothing else is in it).
pub(crate) fn without_ext(ext_lst: &str, named: &str) -> Option<String> {
    let kept: String = direct_child_xml(ext_lst)
        .into_iter()
        .filter(|(_, xml)| !xml.contains(named))
        .map(|(_, xml)| xml)
        .collect();
    (!kept.is_empty()).then(|| {
        let open = ext_lst.find('>').map_or("<extLst>", |i| &ext_lst[..=i]);
        let name = open[1..]
            .split(|c: char| c.is_whitespace() || c == '>')
            .next()
            .unwrap_or("extLst");
        format!("{open}{kept}</{name}>")
    })
}

/// `ext_lst` (already without sparklines) with the groups added.
pub(crate) fn with_sparklines(ext_lst: Option<&str>, groups: &[SparklineGroup]) -> Option<String> {
    let xml = groups_xml(groups);
    if xml.is_empty() {
        return ext_lst.map(str::to_owned);
    }
    let ext = format!("<ext uri=\"{EXT_URI}\" xmlns:x14=\"{NS_X14}\">{xml}</ext>");
    match ext_lst.and_then(|e| e.rfind("</").map(|at| (e, at))) {
        Some((e, at)) => Some(format!("{}{ext}{}", &e[..at], &e[at..])),
        None => Some(format!("<extLst>{ext}</extLst>")),
    }
}

/// Mark the sheets whose groups `change` changed, so that a save writes them.
pub(crate) fn update(
    host: &mut XlsxHost,
    mut change: impl FnMut(usize, &str, &mut Vec<SparklineGroup>),
) {
    for index in 0..host.sheets.len() {
        if host.sheets[index].sparkline_groups.is_empty() {
            continue;
        }
        let before = host.sheets[index].sparkline_groups.clone();
        let name = host.sheets[index].name.clone();
        let groups = &mut host.sheets[index].sparkline_groups;
        change(index, &name, groups);
        for g in groups.iter_mut() {
            g.sparklines.retain(|l| l.host.start.row <= MAX_ROW);
        }
        groups.retain(|g| !g.sparklines.is_empty());
        if *groups != before {
            let id = host.sheets[index].sheet_id;
            host.spark_authored.insert(id);
            host.dirty_sheets.insert(index as u32);
        }
    }
}

/// Every reference of the groups through `rewrite(formula, sheet it is on)`.
pub(crate) fn rewrite_refs(host: &mut XlsxHost, rewrite: &dyn Fn(&str, &str) -> String) {
    update(host, |_, name, groups| {
        for g in groups {
            let lines = g.sparklines.iter_mut().map(|l| &mut l.formula);
            for f in lines.chain([&mut g.date_formula]).flatten() {
                *f = rewrite(f, name);
            }
        }
    });
}

/// The cells of one sheet's sparklines through `at`; `None` takes the sparkline away.
pub(crate) fn move_hosts(
    host: &mut XlsxHost,
    sheet: usize,
    at: &dyn Fn(&CellRange) -> Option<CellRange>,
) {
    update(host, |index, _, groups| {
        if index != sheet {
            return;
        }
        for g in groups {
            g.sparklines = std::mem::take(&mut g.sparklines)
                .into_iter()
                .filter_map(|l| at(&l.host).map(|host| Sparkline { host, ..l }))
                .collect();
        }
    });
}

/// What a cut and paste does with the sparkline of a cell of the sheet it takes cells from.
pub(crate) enum Carry {
    Stays,
    Goes(u32, u32),
}

/// A cut and paste takes the sparklines of its cells along, and drops the ones they land on.
pub(crate) fn carry(host: &mut XlsxHost, from: usize, to: usize, at: &dyn Fn(&CellRange) -> Carry) {
    let mut moved: Vec<SparklineGroup> = Vec::new();
    for g in &host.sheets[from].sparkline_groups {
        let lines: Vec<Sparkline> = g
            .sparklines
            .iter()
            .filter_map(|l| match at(&l.host) {
                Carry::Goes(row, col) => Some(Sparkline {
                    formula: l.formula.clone(),
                    host: cell(row, col),
                }),
                Carry::Stays => None,
            })
            .collect();
        if !lines.is_empty() {
            moved.push(SparklineGroup {
                sparklines: lines,
                ..g.clone()
            });
        }
    }
    if moved.is_empty() {
        return;
    }
    move_hosts(host, from, &|r| {
        matches!(at(r), Carry::Stays).then(|| r.clone())
    });
    for g in &moved {
        for l in &g.sparklines {
            clear(host, to, &l.host);
        }
    }
    host.sheets[to].sparkline_groups.extend(moved);
    touched(host, to);
}

/// Whether a cell of `area` holds a sparkline.
pub(crate) fn any_in(host: &XlsxHost, sheet: u32, area: &CellRange) -> bool {
    host.sheets.get(sheet as usize).is_some_and(|s| {
        let mut lines = s.sparkline_groups.iter().flat_map(|g| &g.sparklines);
        lines.any(|l| inside(area, &l.host))
    })
}

fn inside(area: &CellRange, at: &CellRange) -> bool {
    (area.start.row..=area.end.row).contains(&at.start.row)
        && (area.start.col..=area.end.col).contains(&at.start.col)
}

/// Copy the sparklines of cells of the sheet `from` into cells of `to`, as the fill handle and a paste do: `pairs` names
/// each copied cell and the cell it goes to. The data a copy reads moves with it, like a formula's. On one sheet a copy
/// joins the group of the sparkline it came from.
pub(crate) fn copy_cells(
    host: &mut XlsxHost,
    from: u32,
    to: u32,
    pairs: &[(CellAddress, CellAddress)],
) {
    let Some(source) = host.sheets.get(from as usize) else {
        return;
    };
    let mut places: HashMap<(u32, u32), Vec<CellAddress>> = HashMap::new();
    for (at, dest) in pairs {
        places.entry((at.row, at.col)).or_default().push(*dest);
    }
    let mut made: Vec<(CellRange, SparklineGroup)> = Vec::new();
    for g in &source.sparkline_groups {
        let copies = g.sparklines.iter().flat_map(|l| {
            let at = l.host.start;
            let dests = places.get(&(at.row, at.col)).into_iter().flatten();
            dests.map(move |d| {
                let by = |a: u32, b: u32| a as i32 - b as i32;
                let moved = |f: &String| {
                    let f =
                        translate_formula(&format!("={f}"), by(d.row, at.row), by(d.col, at.col));
                    f.trim_start_matches('=').to_owned()
                };
                Sparkline {
                    // Data that would lie off the sheet is no data.
                    formula: l
                        .formula
                        .as_ref()
                        .map(moved)
                        .filter(|f| !f.contains("#REF!")),
                    host: cell(d.row, d.col),
                }
            })
        });
        let sparklines: Vec<Sparkline> = copies.collect();
        if let (Some(first), false) = (
            g.sparklines
                .iter()
                .find(|l| places.contains_key(&(l.host.start.row, l.host.start.col))),
            sparklines.is_empty(),
        ) {
            made.push((
                first.host.clone(),
                SparklineGroup {
                    sparklines,
                    ..g.clone()
                },
            ));
        }
    }
    if made.is_empty() {
        return;
    }
    let taken: HashSet<(u32, u32)> = (made.iter().flat_map(|(_, g)| &g.sparklines))
        .map(|l| (l.host.start.row, l.host.start.col))
        .collect();
    move_hosts(host, to as usize, &|r| {
        (!taken.contains(&(r.start.row, r.start.col))).then(|| r.clone())
    });
    let groups = &mut host.sheets[to as usize].sparkline_groups;
    for (at, copy) in made {
        let own = groups
            .iter_mut()
            .find(|g| from == to && holds(g, at.start.row, at.start.col));
        match own {
            Some(g) => g.sparklines.extend(copy.sparklines),
            None => groups.push(copy),
        }
    }
    touched(host, to as usize);
}

/// The group with a sparkline in this cell.
pub fn group_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&SparklineGroup> {
    sheet.sparkline_groups.iter().find(|g| holds(g, row, col))
}

fn holds(g: &SparklineGroup, row: u32, col: u32) -> bool {
    g.sparklines
        .iter()
        .any(|l| l.host.start.row == row && l.host.start.col == col)
}

/// What the Sparkline tab shows for the sparkline in a cell.
pub fn state_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<Value> {
    group_at(sheet, row, col).map(|g| {
        let mut told = json!({
            "kind": kind_name(&g.type_),
            "markers": g.markers, "high": g.high, "low": g.low, "first": g.first, "last": g.last,
            "negative": g.negative, "axis": g.display_x_axis, "sameScale": g.min_axis_type == "group",
        });
        if let Some((data, location, one)) = ranges_of(g, row, col) {
            told["data"] = json!(data);
            told["location"] = json!(location);
            told["one"] = json!(one);
        }
        told
    })
}

/// The data and the cells of a group as `insertSparklines` takes them. A group that is no longer one block (rows were put
/// into it) gives those of the sparkline at the cell alone, and `true`.
fn ranges_of(g: &SparklineGroup, row: u32, col: u32) -> Option<(String, String, bool)> {
    let parts: Vec<(&str, CellRange, &CellRange)> = (g.sparklines.iter())
        .map(|l| {
            let formula = l.formula.as_deref()?;
            let (sheet, range) = formula.rsplit_once('!').unwrap_or(("", formula));
            Some((sheet, parse_range(&range.replace('$', ""))?, &l.host))
        })
        .collect::<Option<_>>()?;
    let around = |all: &mut dyn Iterator<Item = &CellRange>| {
        all.cloned().reduce(|a, b| CellRange {
            start: CellAddress {
                row: a.start.row.min(b.start.row),
                col: a.start.col.min(b.start.col),
            },
            end: CellAddress {
                row: a.end.row.max(b.end.row),
                col: a.end.col.max(b.end.col),
            },
        })
    };
    let data = around(&mut parts.iter().map(|p| &p.1))?;
    let location = around(&mut parts.iter().map(|p| p.2))?;
    let text = |sheet: &str, data: &CellRange| match sheet {
        "" => format_range(data),
        _ => format!("{sheet}!{}", format_range(data)),
    };
    let whole = parts.iter().all(|p| p.0 == parts[0].0)
        && split_data(&data, &location).is_ok_and(|pairs| {
            pairs.len() == parts.len()
                && pairs
                    .iter()
                    .all(|(at, from)| parts.iter().any(|p| p.2 == at && p.1 == *from))
        });
    if whole {
        return Some((text(parts[0].0, &data), format_range(&location), false));
    }
    let own = parts.iter().find(|p| inside(p.2, &cell(row, col)))?;
    Some((text(own.0, &own.1), format_range(own.2), true))
}

fn kind_name(type_: &str) -> &str {
    if type_ == "stacked" {
        "winloss"
    } else {
        type_
    }
}

fn kind_of(v: &Value) -> Result<String, EditError> {
    match v.as_str() {
        Some("line") => Ok("line".to_owned()),
        Some("column") => Ok("column".to_owned()),
        Some("winloss") => Ok("stacked".to_owned()),
        _ => Err(refuse(
            "sparkline_invalid",
            "`kind` is line, column or winloss.",
        )),
    }
}

fn sheet_arg(host: &XlsxHost, args: &Value) -> Result<usize, EditError> {
    args.get("sheet")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .filter(|n| *n < host.sheets.len())
        .ok_or_else(|| {
            refuse(
                "sparkline_invalid",
                "`sheet` must be the index of a sheet that exists.",
            )
        })
}

fn cell(row: u32, col: u32) -> CellRange {
    let at = CellAddress { row, col };
    CellRange { start: at, end: at }
}

/// `'My sheet'!B2:F2` or `B2:F2` as the sheet's index and the range.
fn data_range(host: &XlsxHost, home: usize, text: &str) -> Result<(usize, CellRange), EditError> {
    let bad = || refuse("sparkline_data_range", "The data range isn't valid.");
    let text = text.trim().trim_start_matches('=');
    let (sheet, range) = match text.rfind('!') {
        None => (home, text),
        Some(at) => {
            let name = text[..at].trim();
            let name = name
                .strip_prefix('\'')
                .and_then(|n| n.strip_suffix('\''))
                .map_or_else(|| name.to_owned(), |n| n.replace("''", "'"));
            let index = host
                .sheets
                .iter()
                .position(|s| s.name.to_lowercase() == name.to_lowercase())
                .ok_or_else(bad)?;
            (index, &text[at + 1..])
        }
    };
    let range = parse_range(&range.replace('$', "").to_uppercase()).ok_or_else(bad)?;
    if range.end.row > MAX_ROW || range.end.col > MAX_COL {
        return Err(bad());
    }
    Ok((sheet, range))
}

/// The data of each cell of `location`: a row of `data` for each, or a column.
fn split_data(
    data: &CellRange,
    location: &CellRange,
) -> Result<Vec<(CellRange, CellRange)>, EditError> {
    let size = |r: &CellRange| (r.end.row - r.start.row + 1, r.end.col - r.start.col + 1);
    let ((rows, cols), (lr, lc)) = (size(data), size(location));
    if lr > 1 && lc > 1 {
        return Err(refuse(
            "sparkline_location",
            "The location isn't valid: its cells have to be in one column or one row.",
        ));
    }
    let n = lr.max(lc);
    if n as usize > MAX_SPARKLINES {
        return Err(refuse(
            "sparkline_location",
            "The location has too many cells.",
        ));
    }
    let place = |i: u32| {
        if lr > 1 {
            cell(location.start.row + i, location.start.col)
        } else {
            cell(location.start.row, location.start.col + i)
        }
    };
    if n == 1 {
        return if rows == 1 || cols == 1 {
            Ok(vec![(place(0), data.clone())])
        } else {
            Err(refuse(
                "sparkline_data_range",
                "One sparkline takes one row or one column of data. For several, select as many cells for them as the data has rows.",
            ))
        };
    }
    let row_of = |i: u32| CellRange {
        start: CellAddress {
            row: data.start.row + i,
            col: data.start.col,
        },
        end: CellAddress {
            row: data.start.row + i,
            col: data.end.col,
        },
    };
    let col_of = |i: u32| CellRange {
        start: CellAddress {
            row: data.start.row,
            col: data.start.col + i,
        },
        end: CellAddress {
            row: data.end.row,
            col: data.start.col + i,
        },
    };
    // A square block reads the way the location runs: down a column, one row each.
    let by_rows = rows == n && (cols != n || lr > 1);
    if by_rows {
        Ok((0..n).map(|i| (place(i), row_of(i))).collect())
    } else if cols == n {
        Ok((0..n).map(|i| (place(i), col_of(i))).collect())
    } else {
        Err(refuse(
            "sparkline_location",
            format!("{n} sparklines need data with {n} rows or {n} columns; this data has {rows} rows and {cols} columns."),
        ))
    }
}

/// Excel's first Sparkline style.
fn new_group(kind: String) -> SparklineGroup {
    let theme = |theme: f64, tint: Option<f64>| {
        Some(Color {
            rgb: None,
            theme: Some(theme),
            tint,
            indexed: None,
            auto: None,
        })
    };
    let accent = |tint: f64| theme(4.0, Some(tint));
    SparklineGroup {
        type_: kind,
        line_weight: 0.75,
        date_axis: false,
        date_formula: None,
        markers: false,
        high: false,
        low: false,
        first: false,
        last: false,
        negative: false,
        display_empty_cells_as: "gap".to_owned(),
        display_x_axis: false,
        display_hidden: false,
        right_to_left: false,
        min_axis_type: "individual".to_owned(),
        max_axis_type: "individual".to_owned(),
        manual_min: None,
        manual_max: None,
        color_series: accent(-0.499984740745262),
        color_negative: theme(5.0, None),
        color_axis: Some(Color {
            rgb: Some("FF000000".to_owned()),
            theme: None,
            tint: None,
            indexed: None,
            auto: None,
        }),
        color_markers: accent(-0.499984740745262),
        color_first: accent(0.3999755851924192),
        color_last: accent(0.3999755851924192),
        color_high: theme(4.0, None),
        color_low: theme(4.0, None),
        sparklines: Vec::new(),
    }
}

/// Take the sparklines out of the cells of `range`.
fn clear(host: &mut XlsxHost, sheet: usize, range: &CellRange) {
    move_hosts(host, sheet, &|at| (!inside(range, at)).then(|| at.clone()));
}

/// The cells `location` names and the sparkline of each, reading `data`.
fn placed(
    host: &XlsxHost,
    sheet: usize,
    data: &str,
    location: &str,
) -> Result<(CellRange, Vec<Sparkline>), EditError> {
    let (from, data) = data_range(host, sheet, data)?;
    let (to, location) = data_range(host, sheet, location)
        .map_err(|_| refuse("sparkline_location", "The location range isn't valid."))?;
    if to != sheet {
        return Err(refuse(
            "sparkline_location",
            "Sparklines go on the sheet you are on.",
        ));
    }
    let name = quote_sheet(&host.sheets[from].name);
    let sparklines = split_data(&data, &location)?
        .into_iter()
        .map(|(host, data)| Sparkline {
            formula: Some(format!("{name}!{}", format_range(&data))),
            host,
        })
        .collect();
    Ok((location, sparklines))
}

/// Edit Data: the group at a cell reads `data` and stands in `location`; with `one` only the sparkline of that cell does.
fn set_data(
    host: &mut XlsxHost,
    sheet: usize,
    (row, col): (u32, u32),
    args: &Value,
) -> Result<(), EditError> {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let ranges = group_at(&host.sheets[sheet], row, col).map(|g| ranges_of(g, row, col));
    let Some(now) = ranges else {
        return Err(refuse(
            "sparkline_not_found",
            "There is no sparkline in this cell.",
        ));
    };
    let one = args.get("one").and_then(Value::as_bool) == Some(true);
    let at = format_range(&cell(row, col));
    let (data, location) = match (&now, one) {
        (_, true) => ("", at.as_str()),
        (Some((data, location, false)), _) => (data.as_str(), location.as_str()),
        _ => ("", ""),
    };
    let (location, sparklines) = placed(
        host,
        sheet,
        text("data").unwrap_or(data),
        text("location").unwrap_or(location),
    )?;
    let groups = &mut host.sheets[sheet].sparkline_groups;
    let index = groups
        .iter()
        .position(|g| holds(g, row, col))
        .unwrap_or_default();
    let mut group = groups.remove(index);
    if one {
        (group.sparklines)
            .retain(|l| !inside(&l.host, &cell(row, col)) && !inside(&location, &l.host));
        group.sparklines.extend(sparklines);
    } else {
        group.sparklines = sparklines;
    }
    // A cell holds one sparkline: these take the place of others there.
    clear(host, sheet, &location);
    let groups = &mut host.sheets[sheet].sparkline_groups;
    groups.insert(index.min(groups.len()), group);
    Ok(())
}

fn insert(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let sheet = sheet_arg(host, args)?;
    let kind = kind_of(args.get("kind").unwrap_or(&Value::Null))?;
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    let (location, sparklines) = placed(host, sheet, text("data"), text("location"))?;
    let mut group = new_group(kind);
    group.sparklines = sparklines;
    // A cell holds one sparkline: the new one takes the place of the old.
    clear(host, sheet, &location);
    host.sheets[sheet].sparkline_groups.push(group);
    touched(host, sheet);
    Ok(sheet as u32)
}

fn touched(host: &mut XlsxHost, sheet: usize) {
    let id = host.sheets[sheet].sheet_id;
    host.spark_authored.insert(id);
    host.dirty_sheets.insert(sheet as u32);
}

/// `accent1` to `accent6` and `dark1` (they follow the theme), or `#RRGGBB`.
fn color_of(text: &str) -> Option<Color> {
    let hex = text.trim_start_matches('#');
    let theme = match text {
        "dark1" => Some(1),
        _ => text
            .strip_prefix("accent")
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=6).contains(n))
            .map(|n| n + 3),
    };
    let rgb = (theme.is_none() && hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("FF{}", hex.to_uppercase()));
    (theme.is_some() || rgb.is_some()).then(|| Color {
        rgb,
        theme: theme.map(f64::from),
        tint: None,
        indexed: None,
        auto: None,
    })
}

fn set(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let sheet = sheet_arg(host, args)?;
    let num = |key: &str| {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                refuse(
                    "sparkline_invalid",
                    format!("`{key}` must be a cell index."),
                )
            })
    };
    let (row, col) = (num("row")?, num("col")?);
    let kind = args.get("kind").map(kind_of).transpose()?;
    let color = args
        .get("color")
        .map(|c| {
            c.as_str().and_then(color_of).ok_or_else(|| {
                refuse(
                    "sparkline_invalid",
                    "`color` must be accent1 to accent6, dark1 or six hex digits.",
                )
            })
        })
        .transpose()?;
    let flag = |key: &str| match args.get(key) {
        None => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| {
            refuse(
                "sparkline_invalid",
                format!("`{key}` must be true or false."),
            )
        }),
    };
    let same_scale = flag("sameScale")?;
    let flags = [
        flag("markers")?,
        flag("high")?,
        flag("low")?,
        flag("first")?,
        flag("last")?,
        flag("negative")?,
        flag("axis")?,
    ];
    // Last of the checks, and before the look: the cell may leave the group.
    let (mut row, mut col) = (row, col);
    if args.get("data").is_some() || args.get("location").is_some() {
        set_data(host, sheet, (row, col), args)?;
        let still = group_at(&host.sheets[sheet], row, col).is_some();
        if let Some((_, to)) = (args.get("location").and_then(Value::as_str))
            .filter(|_| !still)
            .and_then(|t| data_range(host, sheet, t).ok())
        {
            (row, col) = (to.start.row, to.start.col);
        }
    }
    let group = host.sheets[sheet]
        .sparkline_groups
        .iter_mut()
        .find(|g| holds(g, row, col))
        .ok_or_else(|| refuse("sparkline_not_found", "There is no sparkline in this cell."))?;
    if let Some(kind) = kind {
        group.type_ = kind;
    }
    if let Some(color) = color {
        group.color_series = Some(color);
    }
    let slots = [
        &mut group.markers,
        &mut group.high,
        &mut group.low,
        &mut group.first,
        &mut group.last,
        &mut group.negative,
        &mut group.display_x_axis,
    ];
    for (slot, on) in slots.into_iter().zip(flags) {
        if let Some(on) = on {
            *slot = on;
        }
    }
    if let Some(on) = same_scale {
        let axis = if on { "group" } else { "individual" };
        group.min_axis_type = axis.to_owned();
        group.max_axis_type = axis.to_owned();
        group.manual_min = None;
        group.manual_max = None;
    }
    touched(host, sheet);
    Ok(sheet as u32)
}

fn clear_cmd(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let sheet = sheet_arg(host, args)?;
    let range = args
        .get("range")
        .and_then(Value::as_str)
        .and_then(parse_range)
        .ok_or_else(|| refuse("sparkline_invalid", "`range` must be a range."))?;
    if args.get("group").and_then(Value::as_bool) == Some(true) {
        let inside = |g: &SparklineGroup| {
            g.sparklines.iter().any(|l| {
                (range.start.row..=range.end.row).contains(&l.host.start.row)
                    && (range.start.col..=range.end.col).contains(&l.host.start.col)
            })
        };
        host.sheets[sheet].sparkline_groups.retain(|g| !inside(g));
        touched(host, sheet);
    } else {
        clear(host, sheet, &range);
    }
    Ok(sheet as u32)
}

type Runner = fn(&mut XlsxHost, &Value) -> Result<u32, EditError>;

/// `insertSparklines` `{sheet, kind, data, location}`, `setSparklines` `{sheet, row, col, ...}` for the group at a cell,
/// `clearSparklines` `{sheet, range, group?}`.
pub fn register_sparkline_commands(registry: &mut CommandRegistry) {
    for (id, run) in [
        ("insertSparklines", insert as Runner),
        ("setSparklines", set as Runner),
        ("clearSparklines", clear_cmd as Runner),
    ] {
        registry.register(Command::stub(id, id).with_runner(move |host, args| {
            let sheet = run(host_mut(host)?, args)?;
            Ok(ChangeSet::new(ChangeKind::Format, id).with_sheet(sheet))
        }));
    }
}

#[cfg(test)]
#[path = "sparkline_ops_tests.rs"]
mod tests;
