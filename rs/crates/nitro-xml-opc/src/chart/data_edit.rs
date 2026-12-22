// SPDX-License-Identifier: MIT
//! Edit Data for a chart that came with a file (#1449): read the categories, series names and values it shows, and put
//! new ones in, leaving its look alone. The numbers also sit in the workbook embedded beside the chart;
//! [`data_cells`] says which of its cells hold them.

use serde::{Deserialize, Serialize};

use super::restyle::{attr_of, children, esc, unesc, Part, Span};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChartDataSeries {
    pub name: String,
    pub values: Vec<Option<f64>>,
}

/// What a chart shows: its categories, and one value per category for each series.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChartData {
    pub categories: Vec<String>,
    pub series: Vec<ChartDataSeries>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Text(String),
    Number(f64),
    Empty,
}

/// One cell of the workbook behind a chart; `row` and `col` count from 0.
#[derive(Debug, Clone, PartialEq)]
pub struct DataCell {
    pub sheet: String,
    pub row: u32,
    pub col: u32,
    pub value: CellValue,
}

/// The data behind one of a series' `c:tx`, `c:cat` or `c:val`.
#[derive(Default)]
struct Source {
    formula: Option<String>,
    format: Option<String>,
    points: Vec<Option<String>>,
    numbers: bool,
    /// Categories on more than one level, which this editor shows but can't change.
    levels: bool,
}

fn first(part: &Part, of: &Span, names: &[&str]) -> Option<Span> {
    children(&part.xml, of.inner)
        .into_iter()
        .find(|s| names.contains(&s.name.as_str()))
}

fn inner_text(part: &Part, span: &Span) -> String {
    unesc(&part.xml[span.inner.0..span.inner.1])
}

fn read_source(part: &Part, of: &Span) -> Source {
    let mut out = Source::default();
    let Some(kind) = children(&part.xml, of.inner).into_iter().next() else {
        return out;
    };
    if kind.name == "v" {
        out.points = vec![Some(inner_text(part, &kind))];
        return out;
    }
    out.numbers = kind.name.starts_with("num");
    out.levels = kind.name == "multiLvlStrRef";
    out.formula = first(part, &kind, &["f"]).map(|f| inner_text(part, &f));
    let holder = first(part, &kind, &["numCache", "strCache", "multiLvlStrCache"]).unwrap_or(kind);
    out.format = first(part, &holder, &["formatCode"]).map(|f| inner_text(part, &f));
    let count = first(part, &holder, &["ptCount"])
        .and_then(|c| attr_of(&part.xml, &c, "val")?.parse::<usize>().ok())
        .unwrap_or(0)
        .min(1_048_576);
    out.points = vec![None; count];
    let points = first(part, &holder, &["lvl"]).unwrap_or(holder);
    for pt in children(&part.xml, points.inner)
        .iter()
        .filter(|s| s.name == "pt")
    {
        let Some(i) = attr_of(&part.xml, pt, "idx").and_then(|v| v.parse::<usize>().ok()) else {
            continue;
        };
        if i > 1_048_576 {
            continue;
        }
        if out.points.len() <= i {
            out.points.resize(i + 1, None);
        }
        out.points[i] = first(part, pt, &["v"]).map(|v| inner_text(part, &v));
    }
    out
}

struct Series {
    name: Source,
    categories: Source,
    values: Source,
}

fn series_spans(part: &Part) -> Result<Vec<Span>, String> {
    Ok(part
        .plots()?
        .iter()
        .flat_map(|p| children(&part.xml, p.inner))
        .filter(|s| s.name == "ser")
        .collect())
}

fn read_series(part: &Part, ser: &Span) -> Series {
    let source = |names: &[&str]| {
        first(part, ser, names)
            .map(|s| read_source(part, &s))
            .unwrap_or_default()
    };
    Series {
        name: source(&["tx"]),
        categories: source(&["cat", "xVal"]),
        values: source(&["val", "yVal"]),
    }
}

fn data_of(list: &[Series]) -> ChartData {
    let cats = list
        .iter()
        .find(|s| !s.categories.points.is_empty())
        .map(|s| s.categories.points.as_slice())
        .unwrap_or(&[]);
    let count = list
        .iter()
        .map(|s| s.values.points.len())
        .max()
        .unwrap_or(0)
        .max(cats.len());
    ChartData {
        categories: (0..count)
            .map(|i| match cats.get(i) {
                Some(c) => c.clone().unwrap_or_default(),
                None => (i + 1).to_string(),
            })
            .collect(),
        series: list
            .iter()
            .enumerate()
            .map(|(k, s)| ChartDataSeries {
                name: s
                    .name
                    .points
                    .first()
                    .cloned()
                    .flatten()
                    .unwrap_or_else(|| format!("Series{}", k + 1)),
                values: (0..count)
                    .map(|i| {
                        s.values
                            .points
                            .get(i)?
                            .as_ref()?
                            .trim()
                            .parse()
                            .ok()
                            .filter(|v: &f64| v.is_finite())
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The categories, series names and values the chart shows.
pub fn chart_data(xml: &str) -> Result<ChartData, String> {
    let part = Part::new(xml)?;
    let list: Vec<Series> = series_spans(&part)?
        .iter()
        .map(|s| read_series(&part, s))
        .collect();
    Ok(data_of(&list))
}

pub(super) fn column(mut i: u32) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

pub(super) fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn source_xml(
    formula: Option<&str>,
    format: Option<&str>,
    points: &[Option<String>],
    numbers: bool,
) -> String {
    let pts: String = points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            p.as_ref()
                .map(|p| format!("<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>", esc(p)))
        })
        .collect();
    let kind = if numbers { "num" } else { "str" };
    let code = if numbers {
        format!(
            "<c:formatCode>{}</c:formatCode>",
            esc(format.unwrap_or("General"))
        )
    } else {
        String::new()
    };
    let body = format!("{code}<c:ptCount val=\"{}\"/>{pts}", points.len());
    match formula {
        Some(f) => format!(
            "<c:{kind}Ref><c:f>{}</c:f><c:{kind}Cache>{body}</c:{kind}Cache></c:{kind}Ref>",
            esc(f)
        ),
        None => format!("<c:{kind}Lit>{body}</c:{kind}Lit>"),
    }
}

/// The cells a chart reads, as the formulas a chart part holds (`Sheet1!$B$2:$B$5`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChartCells {
    pub categories: Option<String>,
    /// Name and values of each series.
    pub series: Vec<(Option<String>, String)>,
}

/// Where the formulas point after a change of data.
enum Home<'a> {
    /// Where they did.
    Own,
    /// At a sheet laid out for the chart: categories down column A, one series per column.
    Sheet(&'a str),
    Cells(&'a ChartCells),
}

/// The chart with `data` in place of what it shows. `laid_out`: the sheet written for it, with the
/// categories down column A and one series per column, where the formulas then point; without one they stay.
/// A series added at the end looks like the last one, in the theme's next colour.
pub fn set_chart_data(
    xml: &str,
    data: &ChartData,
    laid_out: Option<&str>,
) -> Result<String, String> {
    put_data(xml, data, laid_out.map_or(Home::Own, Home::Sheet))
}

/// The chart reading `cells`, which hold `data`; its look stays as [`set_chart_data`] keeps it.
pub fn set_chart_cells(xml: &str, data: &ChartData, cells: &ChartCells) -> Result<String, String> {
    put_data(xml, data, Home::Cells(cells))
}

fn put_data(xml: &str, data: &ChartData, home: Home<'_>) -> Result<String, String> {
    let stays = matches!(home, Home::Own);
    let mut part = Part::new(xml)?;
    let spans = series_spans(&part)?;
    if spans.is_empty() {
        return Err("chart_not_editable: the chart has no series".into());
    }
    if part
        .plots()?
        .iter()
        .any(|p| p.name.starts_with("bubble") || p.name.starts_with("stock"))
    {
        return Err(
            "chart_not_editable: the data of a bubble or stock chart can't be changed here".into(),
        );
    }
    let old: Vec<Series> = spans.iter().map(|s| read_series(&part, s)).collect();
    let was = data_of(&old);
    let last_row = data.categories.len() + 1;
    let mut texts: Vec<String> = Vec::new();
    for (k, new) in data.series.iter().enumerate() {
        let (span, read) = (&spans[k.min(spans.len() - 1)], &old[k.min(old.len() - 1)]);
        let added = k >= spans.len();
        let mut ser = Part {
            xml: part.text(span).to_owned(),
        };
        let own = |p: &Part| children(&p.xml, (0, p.xml.len())).into_iter().next();
        let col = column(k as u32 + 1);
        let name_f = match home {
            Home::Own => read.name.formula.clone(),
            Home::Sheet(sheet) => Some(format!("{sheet}!${col}$1")),
            Home::Cells(at) => at.series.get(k).and_then(|s| s.0.clone()),
        };
        let mut put = |names: &[&str], body: String| {
            let Some(span) = own(&ser).and_then(|s| first(&ser, &s, names)) else {
                return false;
            };
            let tag = format!("c:{}", span.name);
            ser.xml
                .replace_range(span.start..span.end, &format!("<{tag}>{body}</{tag}>"));
            true
        };
        let name = [Some(new.name.clone())];
        let named = match &name_f {
            Some(f) => source_xml(Some(f), None, &name, false),
            None => format!("<c:v>{}</c:v>", esc(&new.name)),
        };
        let had_name = put(&["tx"], named.clone());
        let values: Vec<Option<String>> = new.values.iter().map(|v| v.map(number)).collect();
        let val_f = match home {
            Home::Own => read.values.formula.clone(),
            Home::Sheet(sheet) => Some(format!("{sheet}!${col}$2:${col}${last_row}")),
            Home::Cells(at) => at.series.get(k).map(|s| s.1.clone()),
        };
        put(
            &["val", "yVal"],
            source_xml(
                val_f.as_deref(),
                read.values.format.as_deref(),
                &values,
                true,
            ),
        );
        if !stays || data.categories != was.categories {
            if read.categories.levels && stays {
                return Err(
                    "chart_data_linked: this chart's categories are on several levels, which can't be changed here"
                        .into(),
                );
            }
            let numbers = read.categories.numbers
                && data
                    .categories
                    .iter()
                    .all(|c| c.trim().parse::<f64>().is_ok());
            let cats: Vec<Option<String>> = data.categories.iter().cloned().map(Some).collect();
            let cat_f = match home {
                Home::Own => read.categories.formula.clone(),
                Home::Sheet(sheet) => Some(format!("{sheet}!$A$2:$A${last_row}")),
                Home::Cells(at) => at.categories.clone(),
            };
            let body = source_xml(
                cat_f.as_deref(),
                read.categories.format.as_deref(),
                &cats,
                numbers,
            );
            let names = ["cat", "xVal"];
            if matches!(home, Home::Cells(_)) && cat_f.is_none() {
                // Without category cells the points are counted, as Excel does.
                if let Some(old) = own(&ser).and_then(|s| first(&ser, &s, &names)) {
                    ser.xml.replace_range(old.start..old.end, "");
                }
            } else if !put(&names, body.clone()) {
                if let Some(val) = own(&ser).and_then(|s| first(&ser, &s, &["val", "yVal"])) {
                    let tag = if val.name == "val" { "cat" } else { "xVal" };
                    ser.xml
                        .insert_str(val.start, &format!("<c:{tag}>{body}</c:{tag}>"));
                }
            }
        }
        let set_val = |ser: &mut Part, tag: &str, v: usize| {
            if let Some(span) = own(ser).and_then(|s| first(ser, &s, &[tag])) {
                ser.xml
                    .replace_range(span.start..span.end, &format!("<c:{tag} val=\"{v}\"/>"));
            }
        };
        set_val(&mut ser, "idx", k);
        set_val(&mut ser, "order", k);
        if !had_name {
            if let Some(at) = own(&ser).and_then(|s| first(&ser, &s, &["order"])) {
                ser.xml.insert_str(at.end, &format!("<c:tx>{named}</c:tx>"));
            }
        }
        if added {
            // Points formatted one by one, and the id Office gives a series, belong to the one this was copied from.
            while let Some(one) = own(&ser).and_then(|s| first(&ser, &s, &["dPt", "extLst"])) {
                ser.xml.replace_range(one.start..one.end, "");
            }
            for holder in ["spPr", "marker"] {
                if let Some(span) = own(&ser).and_then(|s| first(&ser, &s, &[holder])) {
                    let looks = recoloured(ser.text(&span), k);
                    ser.xml.replace_range(span.start..span.end, &looks);
                }
            }
        }
        texts.push(ser.xml);
    }
    // Series left out go; added ones follow the last one that stays.
    for (k, span) in spans.iter().enumerate().rev() {
        let mut text = texts.get(k).cloned().unwrap_or_default();
        if k + 1 == spans.len() {
            for more in texts.iter().skip(spans.len()) {
                text.push_str(more);
            }
        }
        part.xml.replace_range(span.start..span.end, &text);
    }
    // A combo chart whose line lost its series would keep an empty plot, which Office refuses.
    let plots = part.plots()?;
    if plots.len() > 1 {
        for plot in plots.iter().rev() {
            if first(&part, plot, &["ser"]).is_none() {
                part.xml.replace_range(plot.start..plot.end, "");
            }
        }
        // Nor may an axis stay that no plot uses.
        let used: Vec<String> = part
            .plots()?
            .iter()
            .flat_map(|p| children(&part.xml, p.inner))
            .filter(|s| s.name == "axId")
            .filter_map(|s| attr_of(&part.xml, &s, "val").map(str::to_owned))
            .collect();
        for axis in part.axes()?.iter().rev() {
            let id = first(&part, axis, &["axId"])
                .and_then(|s| attr_of(&part.xml, &s, "val").map(str::to_owned));
            if id.is_some_and(|id| !used.contains(&id)) {
                part.xml.replace_range(axis.start..axis.end, "");
            }
        }
    }
    Ok(part.xml)
}

/// Every solid fill in `look` as the theme's accent for series `k`.
fn recoloured(look: &str, k: usize) -> String {
    let accent = format!(
        "<a:solidFill><a:schemeClr val=\"accent{}\"/></a:solidFill>",
        k % 6 + 1
    );
    let mut out = String::new();
    let mut rest = look;
    while let Some(at) = rest.find("<a:solidFill>") {
        let Some(end) = rest[at..].find("</a:solidFill>") else {
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str(&accent);
        rest = &rest[at + end + "</a:solidFill>".len()..];
    }
    out + rest
}

/// `Sheet1!$B$2:$B$5` as its sheet and cells, in order. `None` for anything but one row or column of one sheet.
fn cells_of(formula: &str) -> Option<(String, Vec<(u32, u32)>)> {
    let (sheet, range) = formula.trim().rsplit_once('!')?;
    if sheet.contains('[') || range.contains(',') {
        return None;
    }
    let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        Some(s) => s.replace("''", "'"),
        None => sheet.to_owned(),
    };
    let cell = |text: &str| -> Option<(u32, u32)> {
        let text = text.replace('$', "");
        let split = text.find(|c: char| c.is_ascii_digit())?;
        let (letters, digits) = text.split_at(split);
        if letters.is_empty() || letters.len() > 3 {
            return None;
        }
        let col = letters.bytes().try_fold(0u32, |n, b| {
            b.is_ascii_alphabetic()
                .then(|| n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1)
        })?;
        let row: u32 = digits.parse().ok()?;
        (row > 0 && row <= 1_048_576).then(|| (row - 1, col - 1))
    };
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    let ((r0, c0), (r1, c1)) = (cell(a)?, cell(b)?);
    if r1 < r0 || c1 < c0 || (r0 != r1 && c0 != c1) {
        return None;
    }
    Some((
        sheet,
        (r0..=r1)
            .flat_map(|r| (c0..=c1).map(move |c| (r, c)))
            .collect(),
    ))
}

/// The workbook cells that change when the chart shows `data`, or `None` when they can't be told: a different number of
/// categories or series, a renamed series (its name may head a table's column), or a formula that isn't a plain range.
pub fn data_cells(xml: &str, data: &ChartData) -> Result<Option<Vec<DataCell>>, String> {
    let part = Part::new(xml)?;
    let old: Vec<Series> = series_spans(&part)?
        .iter()
        .map(|s| read_series(&part, s))
        .collect();
    let was = data_of(&old);
    if was.categories.len() != data.categories.len()
        || was.series.len() != data.series.len()
        || was
            .series
            .iter()
            .zip(&data.series)
            .any(|(a, b)| a.name != b.name)
    {
        return Ok(None);
    }
    let mut out: Vec<DataCell> = Vec::new();
    let mut add = |source: &Source, i: usize, value: CellValue| -> Option<()> {
        let (sheet, cells) = cells_of(source.formula.as_deref()?)?;
        let &(row, col) = cells.get(i)?;
        let cell = DataCell {
            sheet,
            row,
            col,
            value,
        };
        if !out.contains(&cell) {
            out.push(cell);
        }
        Some(())
    };
    for (i, c) in data.categories.iter().enumerate() {
        if *c == was.categories[i] {
            continue;
        }
        for s in &old {
            let value = match c.trim().parse::<f64>() {
                Ok(v) if s.categories.numbers => CellValue::Number(v),
                _ => CellValue::Text(c.clone()),
            };
            if add(&s.categories, i, value).is_none() {
                return Ok(None);
            }
        }
    }
    for (k, s) in data.series.iter().enumerate() {
        for (i, v) in s.values.iter().enumerate() {
            if *v == was.series[k].values[i] {
                continue;
            }
            if add(
                &old[k].values,
                i,
                v.map_or(CellValue::Empty, CellValue::Number),
            )
            .is_none()
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "data_edit_tests.rs"]
mod tests;
