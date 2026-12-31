// SPDX-License-Identifier: MIT
//! PivotTable parts (#624): what a `pivotTableDefinition` and its cache ask for, read into a [`PivotDef`] when it is
//! something the engine works out, and the three parts written back from one.
//!
//! What the engine does not do (groups made by hand, calculated items, value filters, sources elsewhere, ...) is a
//! reason in words: such a PivotTable is shown and saved as it was, and a change to it is refused with that reason.

use std::collections::{BTreeMap, BTreeSet};

use nitro_xml_opc::xml::{ns, Element};

use nitro_xml_opc::small_sort::SmallSort;

use crate::address::{format_range, parse_range};
use crate::builtin_formats::builtin_format;
use crate::model::CellRange;
use crate::numfmt::{
    builtin_format_id, date_to_serial, is_date_format, serial_to_date, UtcDateTime,
};
use crate::pivot::{ItemKind, PivotLayout, PivotStyleInfo};
use crate::pivot_calc::CalcField;
use crate::pivot_dates::{DateGroup, DateUnit, GroupedBy, GroupedField, NumberGroup};
use crate::pivot_engine::{
    Agg, AxisLine, BaseItem, CacheField, ItemOrder, PivotCache, PivotGrid, PivotReport, PivotValue,
    ShowAs, ShowBase, ValueField,
};
use crate::write::fragments::{direct_child_xml, root_namespaces};
use crate::write::xml_out::{attr_str, escape_attr, num, XML_HEADER};
use crate::xml_util::{att, bool_attr_or, elements, x_children, x_first};

/// Where the rows come from.
#[derive(Debug, Clone, PartialEq)]
pub enum PivotSource {
    Range {
        sheet: String,
        range: CellRange,
    },
    /// A table or a defined name.
    Name(String),
}

impl PivotSource {
    /// The attributes of its `worksheetSource`.
    pub fn attrs(&self) -> String {
        match self {
            Self::Range { sheet, range } => {
                format!(
                    "ref=\"{}\" sheet=\"{}\"",
                    format_range(range),
                    escape_attr(sheet)
                )
            }
            Self::Name(name) => format!("name=\"{}\"", escape_attr(name)),
        }
    }

    /// As a person writes it.
    pub fn text(&self) -> String {
        match self {
            Self::Range { sheet, range } => format!(
                "{}!{}",
                crate::edit::sheet_refs::quote_sheet(sheet),
                format_range(range)
            ),
            Self::Name(name) => name.clone(),
        }
    }
}

/// Everything needed to work a PivotTable out again and to write it.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotDef {
    pub source: PivotSource,
    /// The names of the source's columns, then of the fields that groups add, then of the calculated ones: what the
    /// report's indexes stand for.
    pub fields: Vec<String>,
    /// The columns of dates or numbers that are grouped.
    pub groups: Vec<DateGroup>,
    pub calcs: Vec<CalcField>,
    pub report: PivotReport,
    /// Words a file has in another language or a person changed: over the rows, over the columns, on the grand totals.
    pub row_words: Option<String>,
    pub col_words: Option<String>,
    pub grand_words: Option<String>,
    /// Elements of the file's definition that are kept as they are (a pivot chart's formats, extensions), and the
    /// namespaces they are written with.
    pub kept: Vec<(String, String)>,
    pub kept_ns: String,
}

fn index(text: Option<&str>) -> Result<usize, String> {
    text.unwrap_or("0")
        .parse()
        .map_err(|_| "its parts can't be read".to_owned())
}

fn item_value(e: &Element, date1904: bool) -> Option<PivotValue> {
    let v = att(Some(e), "v").unwrap_or_default();
    Some(match e.local.as_str() {
        "s" => PivotValue::Text(crate::xml_util::decode_escapes(v).into()),
        "n" => PivotValue::Number(v.parse().ok()?),
        "d" => PivotValue::Date(serial_of_iso(v, date1904)?),
        "b" => PivotValue::Bool(v == "1" || v == "true"),
        "e" => PivotValue::Error(v.into()),
        "m" => PivotValue::Blank,
        _ => return None,
    })
}

fn serial_of_iso(text: &str, date1904: bool) -> Option<f64> {
    let (day, time) = text.split_once('T').unwrap_or((text, "00:00:00"));
    let mut d = day.splitn(3, '-').map(|p| p.parse::<u32>().ok());
    let mut t = time.trim_end_matches('Z').splitn(3, ':');
    let (hour, minute) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    let secs: f64 = t.next()?.parse().ok()?;
    Some(date_to_serial(
        &UtcDateTime {
            year: d.next()?? as i32,
            month: d.next()??,
            day: d.next()??,
            hour,
            minute,
            second: secs as u32,
            millis: (secs.fract() * 1000.0).round() as u32,
        },
        date1904,
    ))
}

fn iso(serial: f64, date1904: bool) -> String {
    let d = serial_to_date(serial, date1904);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        d.year, d.month, d.day, d.hour, d.minute, d.second
    )
}

/// What a cache definition says about its fields, in the file's order.
struct Read {
    source: PivotSource,
    names: Vec<String>,
    groups: Vec<DateGroup>,
    calcs: Vec<CalcField>,
    /// Each field of the file, in the order this engine lists them ([`PivotDef::fields`]).
    listed: Vec<usize>,
}

/// The fields and the source of a cache definition.
fn read_source(cache: &Element) -> Result<Read, String> {
    let source = x_first(Some(cache), "cacheSource");
    let sheet_source = x_first(source, "worksheetSource")
        .filter(|_| att(source, "type") == Some("worksheet"))
        .filter(|s| crate::xml_util::rel_attr(Some(s), "id").is_none())
        .ok_or("its data is outside this workbook")?;
    let source = match (
        att(Some(sheet_source), "name"),
        att(Some(sheet_source), "sheet"),
        att(Some(sheet_source), "ref").and_then(parse_range),
    ) {
        (Some(name), _, _) => PivotSource::Name(name.to_owned()),
        (None, Some(sheet), Some(range)) => PivotSource::Range {
            sheet: sheet.to_owned(),
            range,
        },
        _ => return Err("its data range is not valid".to_owned()),
    };
    let fields = x_first(Some(cache), "cacheFields")
        .map(|f| x_children(f, "cacheField"))
        .unwrap_or_default();
    if x_first(Some(cache), "calculatedItems").is_some() {
        return Err("it has a calculated item".to_owned());
    }
    let names: Vec<String> = fields
        .iter()
        .map(|f| crate::xml_util::decode_escapes(att(Some(f), "name").unwrap_or_default()))
        .collect();
    let (groups, larger) = read_groups(&fields, &names)?;
    let formula = |f: usize| att(Some(fields[f]), "formula").map(crate::xml_util::decode_escapes);
    let calcs: Vec<(usize, CalcField)> = (0..fields.len())
        .filter_map(|f| {
            let formula = formula(f)?.trim_start_matches('=').to_owned();
            let name = names[f].clone();
            Some((f, CalcField { name, formula }))
        })
        .collect();
    // A file lists the fields in the order they were made, so one with a formula can stand before a group of years.
    let made = |f: &usize| larger.contains(f) || calcs.iter().any(|c| c.0 == *f);
    let mut listed: Vec<usize> = (0..fields.len()).filter(|f| !made(f)).collect();
    listed.extend(&larger);
    listed.extend(calcs.iter().map(|c| c.0));
    Ok(Read {
        source,
        names,
        groups,
        calcs: calcs.into_iter().map(|c| c.1).collect(),
        listed,
    })
}

/// How a field's dates or numbers are grouped.
fn grouped_by(field: &Element) -> Result<Option<GroupedBy>, String> {
    let Some(group) = x_first(Some(field), "fieldGroup") else {
        return Ok(None);
    };
    let range = x_first(Some(group), "rangePr").ok_or("it has groups made by hand")?;
    let own = |name: &str| !bool_attr_or(Some(range), name, true);
    let by = att(Some(range), "groupBy").unwrap_or("range");
    if by == "range" {
        let number = |name: &str| att(Some(range), name).and_then(|n| n.parse::<f64>().ok());
        let end = |auto: &str, name: &str| own(auto).then(|| number(name)).flatten();
        return Ok(Some(GroupedBy::Steps(NumberGroup {
            start: end("autoStart", "startNum"),
            end: end("autoEnd", "endNum"),
            by: number("groupInterval").unwrap_or(1.0),
        })));
    }
    if own("autoStart")
        || own("autoEnd")
        || att(Some(range), "groupInterval").is_some_and(|n| n != "1")
    {
        return Err("its groups start, end or step at a set value".to_owned());
    }
    DateUnit::parse(by)
        .map(|unit| Some(GroupedBy::Unit(unit)))
        .ok_or_else(|| format!("it groups dates by {by}"))
}

/// The groups of a cache: in the column itself, and in the fields after the columns, whose places in the file come second,
/// as this engine lists them: those of each column together, smallest unit first.
fn read_groups(
    fields: &[&Element],
    names: &[String],
) -> Result<(Vec<DateGroup>, Vec<usize>), String> {
    let odd = || "its groups can't be read".to_owned();
    let mut out: Vec<(usize, DateGroup)> = Vec::new();
    let mut larger: Vec<(usize, DateUnit, usize)> = Vec::new();
    for (f, field) in fields.iter().enumerate() {
        let of_data = bool_attr_or(Some(field), "databaseField", true);
        let Some(by) = grouped_by(field)? else {
            if !of_data && att(Some(field), "formula").is_none() {
                return Err(odd());
            }
            continue;
        };
        let name = names[f].clone();
        match by {
            GroupedBy::Unit(unit) if of_data => {
                let units = vec![(unit, name.clone())];
                let group = DateGroup {
                    base: name,
                    units,
                    steps: None,
                };
                out.push((f, group));
            }
            GroupedBy::Steps(steps) if of_data => {
                out.push((f, DateGroup::of_numbers(&name, steps)))
            }
            GroupedBy::Unit(unit) => {
                let base = index(att(x_first(Some(field), "fieldGroup"), "base"))?;
                larger.push((base, unit, f));
            }
            GroupedBy::Steps(_) => return Err(odd()),
        }
    }
    larger.small_sort_by_key(|l| (l.0, l.1));
    for (base, unit, f) in &larger {
        let group = out.iter_mut().find(|(b, _)| b == base).ok_or_else(odd)?;
        if group.1.units.last().is_none_or(|last| last.0 >= *unit) {
            return Err(odd());
        }
        group.1.units.push((*unit, names[*f].clone()));
    }
    let places = larger.into_iter().map(|l| l.2).collect();
    Ok((out.into_iter().map(|g| g.1).collect(), places))
}

/// The field indexes of `rowFields` or `colFields`; `-2` (the values) only where `values_last` lets it stand: at the end.
fn axis_fields(root: &Element, list: &str, values_last: bool) -> Result<Vec<usize>, String> {
    let entries = x_first(Some(root), list)
        .map(|l| x_children(l, "field"))
        .unwrap_or_default();
    let last = entries.len().saturating_sub(1);
    let mut out = Vec::new();
    for (i, f) in entries.iter().enumerate() {
        match att(Some(f), "x") {
            Some("-2") if values_last && i == last => {}
            Some("-2") => return Err("its values are laid out in rows".to_owned()),
            x => out.push(index(x)?),
        }
    }
    Ok(out)
}

/// `dataField/@baseItem` for the item before or after the one a number stands at.
const PREVIOUS_ITEM: usize = 1_048_828;
const NEXT_ITEM: usize = 1_048_829;

/// Read a definition and its cache. The error says, after "because", what keeps the engine from working it out.
///
/// `custom` holds the workbook's own number formats by id ([`custom_formats`]); `sliced` names the fields its slicers
/// filter by.
pub fn read_def(
    root: &Element,
    xml: &str,
    cache: &Element,
    date1904: bool,
    custom: &BTreeMap<u32, String>,
    sliced: &[String],
) -> Result<PivotDef, String> {
    let Read {
        source,
        names,
        groups,
        calcs,
        listed: canonical,
    } = read_source(cache)?;
    let fields: Vec<&Element> = x_first(Some(root), "pivotFields")
        .map(|f| x_children(f, "pivotField"))
        .unwrap_or_default();
    if fields.len() != names.len() {
        return Err("its fields don't match its data".to_owned());
    }
    if x_first(Some(root), "filters").is_some() {
        return Err("it has a label, date or value filter".to_owned());
    }
    if x_first(Some(root), "pivotHierarchies").is_some() {
        return Err("it uses a data model".to_owned());
    }
    let mut report = PivotReport {
        rows: axis_fields(root, "rowFields", false)?,
        cols: axis_fields(root, "colFields", true)?,
        grand_col: bool_attr_or(Some(root), "rowGrandTotals", true),
        grand_row: bool_attr_or(Some(root), "colGrandTotals", true),
        sliced: (0..names.len())
            .filter(|f| sliced.contains(&names[*f]))
            .collect(),
        ..PivotReport::default()
    };
    let cache_fields = x_first(Some(cache), "cacheFields")
        .map(|f| x_children(f, "cacheField"))
        .unwrap_or_default();

    // The values a field of the file lists: its groups, or what is in its column.
    let shared_of = |f: usize| -> Vec<&Element> {
        let own = cache_fields.get(f).copied();
        x_first(x_first(own, "fieldGroup"), "groupItems")
            .or_else(|| x_first(own, "sharedItems"))
            .map(|s| elements(s).collect())
            .unwrap_or_default()
    };
    let nth_item = |f: usize, at: usize| -> Result<PivotValue, String> {
        let list = x_first(fields.get(f).copied(), "items").map(|l| x_children(l, "item"));
        let item = list.as_ref().and_then(|l| l.get(at)).copied();
        let place = index(att(item, "x"))?;
        let shared = shared_of(f);
        let value = item.and_then(|_| item_value(shared.get(place)?, date1904));
        value.ok_or_else(|| "a number is compared with an item it doesn't have".to_owned())
    };

    let mut single: Vec<(usize, usize)> = Vec::new();
    if let Some(pages) = x_first(Some(root), "pageFields") {
        for p in x_children(pages, "pageField") {
            let f = index(att(Some(p), "fld"))?;
            report.filters.push(f);
            if let Some(item) = att(Some(p), "item") {
                single.push((f, index(Some(item))?));
            }
        }
        if att(Some(root), "pageOverThenDown") == Some("1")
            || att(Some(root), "pageWrap").is_some_and(|n| n != "0")
        {
            return Err("its filters stand in more than one column".to_owned());
        }
    }
    let listed: Vec<usize> = (0..fields.len()).filter(|f| report.lists(*f)).collect();
    if report
        .rows
        .iter()
        .chain(&report.cols)
        .chain(&report.filters)
        .any(|f| *f >= fields.len())
    {
        return Err("its parts can't be read".to_owned());
    }
    let mut subtotals: Option<bool> = None;
    for &f in &listed {
        let e = fields[f];
        let on = |name: &str| bool_attr_or(Some(e), name, false);
        if x_first(Some(e), "autoSortScope").is_some() {
            return Err("it is sorted by a value".to_owned());
        }
        if on("autoShow") || on("measureFilter") {
            return Err("it has a top 10 or value filter".to_owned());
        }
        if on("showAll") || on("insertBlankRow") {
            return Err("it shows items with no data, or blank lines between items".to_owned());
        }
        if Agg::ALL.iter().any(|a| {
            on(&format!(
                "{}Subtotal",
                if a.0 == Agg::Count {
                    "countA"
                } else {
                    attr_name(a.0)
                }
            ))
        }) {
            return Err("it has subtotals of its own".to_owned());
        }
        // Whether a field that can have a subtotal shows one: the last field of an axis never does.
        let inner = !report.on_axis(f)
            || report.rows.last() == Some(&f)
            || report.cols.last() == Some(&f)
            || report.filters.contains(&f);
        if !inner {
            let shows = bool_attr_or(Some(e), "defaultSubtotal", true);
            if subtotals.is_some_and(|s| s != shows) {
                return Err("only some of its fields have subtotals".to_owned());
            }
            subtotals = Some(shows);
        }
        let own = cache_fields.get(f).copied();
        let shared = shared_of(f);
        let grouped = x_first(own, "fieldGroup").is_some();
        let mut places = Vec::new();
        let list = x_first(Some(e), "items")
            .map(|l| x_children(l, "item"))
            .unwrap_or_default();
        let mut order = Vec::new();
        for (at, item) in list.iter().enumerate() {
            if att(Some(item), "t").is_some_and(|t| t != "data") {
                continue;
            }
            if att(Some(item), "n").is_some() {
                return Err("some of its items were renamed".to_owned());
            }
            let place = index(att(Some(item), "x"))?;
            places.push(place);
            let value = shared
                .get(place)
                .and_then(|v| item_value(v, date1904))
                .ok_or("its parts can't be read")?;
            let off = match single.iter().find(|(field, _)| *field == f) {
                Some((_, one)) => *one != at,
                None => bool_attr_or(Some(item), "h", false),
            };
            if off {
                report.hidden.entry(f).or_default().push(value.clone());
            }
            if !bool_attr_or(Some(item), "sd", true) {
                report.collapsed.entry(f).or_default().push(value.clone());
            }
            order.push(value);
        }
        let order = match att(Some(e), "sortType") {
            Some("ascending") => ItemOrder::Ascending,
            Some("descending") => ItemOrder::Descending,
            // Groups of dates in their own order need no list, which would miss next year's.
            _ if grouped && places.is_sorted() => ItemOrder::Ascending,
            _ => ItemOrder::Listed(order),
        };
        report.order.insert(f, order);
    }
    report.subtotals = subtotals.unwrap_or(true);

    // The form each row field takes; mixed forms are not worked out.
    let forms: BTreeSet<(bool, bool)> = report
        .rows
        .iter()
        .map(|f| {
            let e = Some(fields[*f]);
            (
                bool_attr_or(e, "compact", true),
                bool_attr_or(e, "outline", true),
            )
        })
        .collect();
    let compact = bool_attr_or(Some(root), "compact", true);
    report.layout = match forms.iter().next() {
        _ if forms.len() > 1 => return Err("its fields are laid out in different forms".to_owned()),
        Some((_, false)) => PivotLayout::Tabular,
        Some((false, true)) => PivotLayout::Outline,
        Some((true, true)) => PivotLayout::Compact,
        None if compact => PivotLayout::Compact,
        None => PivotLayout::Tabular,
    };

    if let Some(data) = x_first(Some(root), "dataFields") {
        for d in x_children(data, "dataField") {
            let show = ShowAs::parse(att(Some(d), "showDataAs").unwrap_or("normal"))
                .filter(|_| x_first(Some(d), "extLst").is_none())
                .ok_or("it shows values as a rank, an index or a share of a parent's total")?;
            let field = index(att(Some(d), "fld"))?;
            let agg = Agg::parse(att(Some(d), "subtotal").unwrap_or("sum"))
                .ok_or("its parts can't be read")?;
            let base = show.has_base().then(|| {
                let field = index(att(Some(d), "baseField"))?;
                let at = index(att(Some(d), "baseItem"))?;
                let item = match at {
                    _ if !show.has_item() || at == PREVIOUS_ITEM => BaseItem::Previous,
                    NEXT_ITEM => BaseItem::Next,
                    _ => BaseItem::Item(nth_item(field, at)?),
                };
                Ok::<_, String>(ShowBase { field, item })
            });
            let base = base.transpose()?;
            if field >= names.len() || base.as_ref().is_some_and(|b| b.field >= names.len()) {
                return Err("its parts can't be read".to_owned());
            }
            report.values.push(ValueField {
                field,
                agg,
                show,
                base,
                name: att(Some(d), "name").map_or_else(
                    || format!("{} of {}", agg.word(), names[field]),
                    crate::xml_util::decode_escapes,
                ),
                num_fmt: att(Some(d), "numFmtId")
                    .and_then(|id| id.parse().ok())
                    .and_then(|id| {
                        custom
                            .get(&id)
                            .map(String::as_str)
                            .or_else(|| builtin_format(id))
                    })
                    .unwrap_or("General")
                    .to_owned(),
            });
        }
    }
    let kept = direct_child_xml(xml)
        .into_iter()
        .filter(|(name, _)| matches!(name.as_str(), "chartFormats" | "extLst"))
        .collect();
    let words = |name: &str| att(Some(root), name).map(crate::xml_util::decode_escapes);
    let first_calc = canonical.len() - calcs.len();
    let report = report.moved(&|f| canonical.iter().position(|c| *c == f));
    if (first_calc..canonical.len()).any(|f| report.lists(f)) {
        return Err("its parts can't be read".to_owned());
    }
    Ok(PivotDef {
        source,
        fields: canonical.iter().map(|f| names[*f].clone()).collect(),
        groups,
        calcs,
        report,
        row_words: words("rowHeaderCaption"),
        col_words: words("colHeaderCaption"),
        grand_words: words("grandTotalCaption"),
        kept,
        kept_ns: root_namespaces(Some(xml), &[("", ns::X)], &[]),
    })
}

/// The items a cache lists for the field `name`, in the file's order: what a slicer's buttons stand for until the
/// PivotTable is worked out here.
pub fn listed_items(
    cache: &Element,
    name: &str,
    date1904: bool,
    custom: &BTreeMap<u32, String>,
) -> Option<CacheField> {
    let fields = x_first(Some(cache), "cacheFields").map(|f| x_children(f, "cacheField"))?;
    let field = fields.iter().copied().find(|f| {
        crate::xml_util::decode_escapes(att(Some(f), "name").unwrap_or_default()) == name
    })?;
    let id = att(Some(field), "numFmtId").and_then(|id| id.parse().ok());
    let num_fmt = id.and_then(|id| {
        let own = custom.get(&id).map(String::as_str);
        own.or_else(|| builtin_format(id))
    });
    // Grouped dates and numbers show their groups.
    let list = x_first(x_first(Some(field), "fieldGroup"), "groupItems")
        .or_else(|| x_first(Some(field), "sharedItems"))?;
    let values = |list: &Element| -> Vec<PivotValue> {
        elements(list)
            .map(|v| item_value(v, date1904).unwrap_or(PivotValue::Blank))
            .collect()
    };
    let items = values(list);
    // The groups the dates or numbers of the column fall in.
    let at = || {
        let by = grouped_by(field).ok()??;
        let own = bool_attr_or(Some(field), "databaseField", true);
        let base = index(att(x_first(Some(field), "fieldGroup"), "base")).ok();
        let base = if own {
            Some(field)
        } else {
            fields.get(base?).copied()
        };
        let days = values(x_first(base, "sharedItems")?);
        let days = CacheField {
            at: (0..days.len() as u32).collect(),
            items: days,
            ..CacheField::default()
        };
        let days = PivotCache {
            fields: vec![days],
            ..PivotCache::default()
        };
        let group = match by {
            GroupedBy::Unit(unit) => DateGroup::new("", vec![unit]),
            GroupedBy::Steps(steps) => DateGroup::of_numbers("", steps),
        };
        let mut all = days.grouped(&[group], date1904);
        let groups = all.fields.swap_remove(0);
        (groups.items.len() == items.len()).then_some(groups.at)
    };
    let at = at().unwrap_or_default();
    Some(CacheField {
        name: name.to_owned(),
        num_fmt: num_fmt.unwrap_or("General").to_owned(),
        items,
        at,
        in_order: x_first(Some(field), "fieldGroup").is_some(),
    })
}

/// The number slicers know a cache by (`x14:pivotCacheDefinition/@pivotCacheId`).
pub fn slicer_cache_id(xml: &str) -> Option<u32> {
    let at = xml.find("pivotCacheId=\"")? + "pivotCacheId=\"".len();
    xml[at..].split('"').next()?.parse().ok()
}

/// The file's word for a subtotal function on a field (`avgSubtotal`, `stdDevPSubtotal`).
fn attr_name(agg: Agg) -> &'static str {
    match agg {
        Agg::Average => "avg",
        Agg::CountNums => "count",
        Agg::StdDevP => "stdDevP",
        Agg::VarP => "varP",
        other => other.name(),
    }
}

/// The id of a built-in number format, for the attributes that take only an id.
/// The number formats `styles.xml` defines, by id.
pub fn custom_formats(styles: &Element) -> BTreeMap<u32, String> {
    let list = x_first(Some(styles), "numFmts");
    let all = list.map(|l| x_children(l, "numFmt")).unwrap_or_default();
    all.into_iter()
        .filter_map(|e| {
            let id = att(Some(e), "numFmtId")?.parse().ok()?;
            Some((id, att(Some(e), "formatCode")?.to_owned()))
        })
        .collect()
}

/// The id a format code has in the saved styles, for the ones that are not built in.
pub type FormatIds<'a> = &'a dyn Fn(&str) -> Option<u32>;

fn format_id(code: &str, ids: FormatIds<'_>) -> Option<u32> {
    builtin_format_id(code)
        .map(u32::from)
        .or_else(|| ids(code))
        .filter(|id| *id != 0)
}

fn axis_items(tag: &str, lines: &[AxisLine]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut out = format!("<{tag} count=\"{}\">", lines.len());
    for line in lines {
        out.push_str("<i");
        match line.kind {
            ItemKind::Subtotal => out.push_str(" t=\"default\""),
            ItemKind::Grand => out.push_str(" t=\"grand\""),
            _ => {}
        }
        for (name, n) in [("r", line.depth), ("i", line.value)] {
            if n > 0 {
                out.push_str(&format!(" {name}=\"{n}\""));
            }
        }
        if line.items.is_empty() {
            out.push_str("/>");
            continue;
        }
        out.push('>');
        for &x in &line.items {
            if x == 0 {
                out.push_str("<x/>");
            } else {
                out.push_str(&format!("<x v=\"{x}\"/>"));
            }
        }
        out.push_str("</i>");
    }
    out.push_str(&format!("</{tag}>"));
    out
}

fn field_list(tag: &str, fields: &[i64]) -> String {
    if fields.is_empty() {
        return String::new();
    }
    let list: String = fields
        .iter()
        .map(|f| format!("<field x=\"{f}\"/>"))
        .collect();
    format!("<{tag} count=\"{}\">{list}</{tag}>", fields.len())
}

fn pivot_field(
    def: &PivotDef,
    cache: &PivotCache,
    grid: &PivotGrid,
    f: usize,
    ids: FormatIds<'_>,
) -> String {
    let report = &def.report;
    let field = &cache.fields[f];
    if cache.is_calc(f) {
        let used = report.values.iter().any(|v| v.field == f);
        return format!(
            "<pivotField{} dragToRow=\"0\" dragToCol=\"0\" dragToPage=\"0\" showAll=\"0\" defaultSubtotal=\"0\"/>",
            if used { " dataField=\"1\"" } else { "" }
        );
    }
    let axis = if report.rows.contains(&f) {
        Some("axisRow")
    } else if report.cols.contains(&f) {
        Some("axisCol")
    } else {
        report.filters.contains(&f).then_some("axisPage")
    };
    let mut attrs = attr_str("axis", axis);
    if report.values.iter().any(|v| v.field == f) {
        attrs.push_str(" dataField=\"1\"");
    }
    if is_date_format(&field.num_fmt) {
        attrs.push_str(&format!(
            " numFmtId=\"{}\"",
            format_id(&field.num_fmt, ids).unwrap_or(14)
        ));
    }
    match report.layout {
        PivotLayout::Compact => {}
        PivotLayout::Outline => attrs.push_str(" compact=\"0\""),
        PivotLayout::Tabular => attrs.push_str(" compact=\"0\" outline=\"0\""),
    }
    let Some(items) = grid.items.get(&f) else {
        return format!("<pivotField{attrs} showAll=\"0\"/>");
    };
    let hidden = report.hidden.get(&f).map_or(&[][..], Vec::as_slice);
    let folded = report.collapsed.get(&f).map_or(&[][..], Vec::as_slice);
    if axis == Some("axisPage") && !hidden.is_empty() && shown_one(field, items, hidden).is_none() {
        attrs.push_str(" multipleItemSelectionAllowed=\"1\"");
    }
    attrs.push_str(" showAll=\"0\"");
    match report.order.get(&f).unwrap_or(&ItemOrder::Ascending) {
        ItemOrder::Ascending => attrs.push_str(" sortType=\"ascending\""),
        ItemOrder::Descending => attrs.push_str(" sortType=\"descending\""),
        ItemOrder::Listed(_) => {}
    }
    if !report.subtotals {
        attrs.push_str(" defaultSubtotal=\"0\"");
    }
    let one = if axis == Some("axisPage") {
        shown_one(field, items, hidden)
    } else {
        None
    };
    let mut list = String::new();
    for &x in items {
        let value = &field.items[x as usize];
        let off = one.is_none() && hidden.iter().any(|h| h.same(value));
        let shut = folded.iter().any(|h| h.same(value));
        list.push_str(&format!(
            "<item{}{} x=\"{x}\"/>",
            if off { " h=\"1\"" } else { "" },
            if shut { " sd=\"0\"" } else { "" },
        ));
    }
    if report.subtotals {
        list.push_str("<item t=\"default\"/>");
    }
    let count = items.len() + usize::from(report.subtotals);
    format!("<pivotField{attrs}><items count=\"{count}\">{list}</items></pivotField>")
}

/// The position of the one item a filter shows, when it shows just one.
pub fn shown_one(field: &CacheField, items: &[u32], hidden: &[PivotValue]) -> Option<usize> {
    if hidden.is_empty() {
        return None;
    }
    let mut shown = items
        .iter()
        .enumerate()
        .filter(|(_, x)| !hidden.iter().any(|h| h.same(&field.items[**x as usize])));
    let first = shown.next()?.0;
    shown.next().is_none().then_some(first)
}

/// `pivotTableDefinition`. `body` is where the report stands, header band included and filters not.
#[allow(clippy::too_many_arguments)]
pub fn definition_xml(
    name: &str,
    cache_id: u32,
    def: &PivotDef,
    cache: &PivotCache,
    grid: &PivotGrid,
    body: &CellRange,
    style: &PivotStyleInfo,
    ids: FormatIds<'_>,
) -> String {
    let report = &def.report;
    let nv = report.values.len();
    let ns_attrs = if def.kept_ns.is_empty() {
        format!(" xmlns=\"{}\"", ns::X)
    } else {
        def.kept_ns.clone()
    };
    let flag = |name: &str, on: bool, value: &str| {
        if on {
            format!(" {name}=\"{value}\"")
        } else {
            String::new()
        }
    };
    let mut out = format!(
        "{XML_HEADER}<pivotTableDefinition{ns_attrs} name=\"{}\" cacheId=\"{cache_id}\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" dataCaption=\"Values\"",
        escape_attr(name)
    );
    out.push_str(&attr_str("grandTotalCaption", def.grand_words.as_deref()));
    out.push_str(" updatedVersion=\"6\" minRefreshableVersion=\"3\" useAutoFormatting=\"1\"");
    out.push_str(&flag("rowGrandTotals", !report.grand_col, "0"));
    out.push_str(&flag("colGrandTotals", !report.grand_row, "0"));
    out.push_str(" itemPrintTitles=\"1\" createdVersion=\"6\" indent=\"0\"");
    out.push_str(match report.layout {
        PivotLayout::Compact => " outline=\"1\" outlineData=\"1\"",
        PivotLayout::Outline => " compact=\"0\" compactData=\"0\" outline=\"1\" outlineData=\"1\"",
        PivotLayout::Tabular => " compact=\"0\" compactData=\"0\"",
    });
    out.push_str(" multipleFieldFilters=\"0\"");
    if def.kept.iter().any(|(n, _)| n == "chartFormats") {
        out.push_str(" chartFormat=\"1\"");
    }
    out.push_str(&attr_str("rowHeaderCaption", def.row_words.as_deref()));
    out.push_str(&attr_str("colHeaderCaption", def.col_words.as_deref()));
    let empty = grid.first_data_row == 0;
    let first_header = usize::from(!(report.cols.is_empty() && nv > 1));
    let pages = report.filters.len();
    let page_attrs = if pages > 0 {
        format!(" rowPageCount=\"{pages}\" colPageCount=\"1\"")
    } else {
        String::new()
    };
    out.push_str(&format!(
        "><location ref=\"{}\" firstHeaderRow=\"{}\" firstDataRow=\"{}\" firstDataCol=\"{}\"{page_attrs}/>",
        format_range(body),
        if empty { 1 } else { first_header },
        grid.first_data_row.max(1),
        grid.first_data_col,
    ));
    out.push_str(&format!("<pivotFields count=\"{}\">", cache.fields.len()));
    for f in 0..cache.fields.len() {
        out.push_str(&pivot_field(def, cache, grid, f, ids));
    }
    out.push_str("</pivotFields>");
    let signed = |fields: &[usize]| fields.iter().map(|f| *f as i64).collect::<Vec<_>>();
    out.push_str(&field_list("rowFields", &signed(&report.rows)));
    out.push_str(&axis_items("rowItems", &grid.row_lines));
    let mut cols = signed(&report.cols);
    if nv > 1 {
        cols.push(-2);
    }
    out.push_str(&field_list("colFields", &cols));
    out.push_str(&axis_items("colItems", &grid.col_lines));
    if pages > 0 {
        out.push_str(&format!("<pageFields count=\"{pages}\">"));
        for &f in &report.filters {
            let hidden = report.hidden.get(&f).map_or(&[][..], Vec::as_slice);
            let one = shown_one(&cache.fields[f], &grid.items[&f], hidden);
            let item = one.map_or_else(String::new, |i| format!(" item=\"{i}\""));
            out.push_str(&format!("<pageField fld=\"{f}\"{item} hier=\"-1\"/>"));
        }
        out.push_str("</pageFields>");
    }
    if nv > 0 {
        out.push_str(&format!("<dataFields count=\"{nv}\">"));
        for v in &report.values {
            let agg = (v.agg != Agg::Sum).then(|| v.agg.name());
            let fmt = format_id(&v.num_fmt, ids)
                .map_or_else(String::new, |id| format!(" numFmtId=\"{id}\""));
            let base = v.base.as_ref().filter(|_| v.show.has_base());
            let base_field = base.map_or(0, |b| b.field);
            let base_item = base
                .filter(|_| v.show.has_item())
                .map_or(0, |b| match &b.item {
                    BaseItem::Previous => PREVIOUS_ITEM,
                    BaseItem::Next => NEXT_ITEM,
                    BaseItem::Item(item) => {
                        let items = grid.items.get(&b.field).map_or(&[][..], Vec::as_slice);
                        let same = |x: &u32| cache.fields[b.field].items[*x as usize].same(item);
                        items.iter().position(same).unwrap_or(0)
                    }
                });
            out.push_str(&format!(
                "<dataField{} fld=\"{}\"{}{} baseField=\"{base_field}\" baseItem=\"{base_item}\"{fmt}/>",
                attr_str("name", Some(&v.name)),
                v.field,
                attr_str("subtotal", agg),
                attr_str(
                    "showDataAs",
                    (v.show != ShowAs::Normal).then(|| v.show.name())
                ),
            ));
        }
        out.push_str("</dataFields>");
    }
    let kept = |out: &mut String, name: &str| {
        for (_, xml) in def.kept.iter().filter(|(n, _)| n == name) {
            out.push_str(xml);
        }
    };
    kept(&mut out, "chartFormats");
    let bit = |on: bool| u8::from(on);
    out.push_str(&format!(
        "<pivotTableStyleInfo{} showRowHeaders=\"{}\" showColHeaders=\"{}\" showRowStripes=\"{}\" showColStripes=\"{}\" showLastColumn=\"{}\"/>",
        attr_str("name", style.name.as_deref()),
        bit(style.show_row_headers),
        bit(style.show_col_headers),
        bit(style.show_row_stripes),
        bit(style.show_col_stripes),
        bit(style.show_last_column),
    ));
    kept(&mut out, "extLst");
    out.push_str("</pivotTableDefinition>");
    out
}

fn value_xml(v: &PivotValue, date1904: bool) -> String {
    match v {
        PivotValue::Number(n) => format!("<n v=\"{}\"/>", num(*n)),
        PivotValue::Date(n) => format!("<d v=\"{}\"/>", iso(*n, date1904)),
        PivotValue::Text(s) => format!("<s v=\"{}\"/>", escape_attr(s)),
        PivotValue::Bool(b) => format!("<b v=\"{}\"/>", u8::from(*b)),
        PivotValue::Error(e) => format!("<e v=\"{}\"/>", escape_attr(e)),
        PivotValue::Blank => "<m/>".to_owned(),
    }
}

/// Fields whose values are listed once and pointed at: every field on an axis, and every field that holds text.
fn shared(field: &CacheField, on_axis: bool) -> bool {
    on_axis
        || field.items.iter().any(|v| {
            matches!(
                v,
                PivotValue::Text(_) | PivotValue::Bool(_) | PivotValue::Error(_)
            )
        })
}

fn shared_items(field: &CacheField, listed: bool, date1904: bool) -> String {
    let has = |test: fn(&PivotValue) -> bool| field.items.iter().any(test);
    let text = has(|v| {
        matches!(
            v,
            PivotValue::Text(_) | PivotValue::Bool(_) | PivotValue::Error(_)
        )
    });
    let (blank, number, date) = (
        has(|v| matches!(v, PivotValue::Blank)),
        has(|v| matches!(v, PivotValue::Number(_))),
        has(|v| matches!(v, PivotValue::Date(_))),
    );
    let mut attrs = String::new();
    let mut put = |name: &str, value: &str| attrs.push_str(&format!(" {name}=\"{value}\""));
    if !text && !blank && (number || date) {
        put("containsSemiMixedTypes", "0");
    }
    if date && !number && !text {
        put("containsNonDate", "0");
        put("containsDate", "1");
    }
    if !text && (number || date || blank) {
        put("containsString", "0");
    }
    if blank {
        put("containsBlank", "1");
    }
    if text && (number || date) {
        put("containsMixedTypes", "1");
    }
    let numbers = || {
        field.items.iter().filter_map(|v| match v {
            PivotValue::Number(n) | PivotValue::Date(n) => Some(*n),
            _ => None,
        })
    };
    let (min, max) = numbers().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), n| {
        (a.min(n), b.max(n))
    });
    if number {
        put("containsNumber", "1");
        if numbers().all(|n| n.fract() == 0.0) {
            put("containsInteger", "1");
        }
        put("minValue", &num(min));
        put("maxValue", &num(max));
    } else if date {
        put("minDate", &iso(min, date1904));
        // One past the last day, as Excel writes it.
        put("maxDate", &iso(max.floor() + 1.0, date1904));
    }
    if !listed {
        return format!("<sharedItems{attrs}/>");
    }
    attrs.push_str(&format!(" count=\"{}\"", field.items.len()));
    if field
        .items
        .iter()
        .any(|v| matches!(v, PivotValue::Text(s) if s.chars().count() > 255))
    {
        attrs.push_str(" longText=\"1\"");
    }
    let list: String = field.items.iter().map(|v| value_xml(v, date1904)).collect();
    format!("<sharedItems{attrs}>{list}</sharedItems>")
}

/// Whether the cache lists the values of the column `f` once and points at them.
fn lists(cache: &PivotCache, axes: &BTreeSet<usize>, f: usize) -> bool {
    cache.raw.contains_key(&f) || shared(&cache.fields[f], axes.contains(&f))
}

/// `fieldGroup`: the groups of a field. `par` is the field of the largest unit, on the column itself.
fn group_xml(cache: &PivotCache, g: &GroupedField, par: Option<usize>, date1904: bool) -> String {
    let par = par.map_or_else(String::new, |p| format!(" par=\"{p}\""));
    let items = &cache.fields[g.field].items;
    let list: String = items.iter().map(|v| value_xml(v, date1904)).collect();
    let range = match g.by {
        GroupedBy::Unit(unit) => format!(
            "groupBy=\"{}\" startDate=\"{}\" endDate=\"{}\"",
            unit.name(),
            iso(g.from, date1904),
            iso(g.to, date1904)
        ),
        GroupedBy::Steps(steps) => format!(
            "{}{}startNum=\"{}\" endNum=\"{}\" groupInterval=\"{}\"",
            steps.start.map_or("", |_| "autoStart=\"0\" "),
            steps.end.map_or("", |_| "autoEnd=\"0\" "),
            num(g.from),
            num(g.to),
            num(steps.by)
        ),
    };
    format!(
        "<fieldGroup{par} base=\"{}\"><rangePr {range}/><groupItems count=\"{}\">{list}</groupItems></fieldGroup>",
        g.base,
        items.len(),
    )
}

/// `pivotCacheDefinition`. `axes` are the fields any PivotTable of this cache has on an axis; `records` the
/// relationship id of the records part; `slicers` the number its slicers know it by. Excel works the report out again as
/// it opens the file (`refreshOnLoad`).
#[allow(clippy::too_many_arguments)]
pub fn cache_xml(
    source: &PivotSource,
    cache: &PivotCache,
    axes: &BTreeSet<usize>,
    records: Option<&str>,
    slicers: Option<u32>,
    date1904: bool,
    ids: FormatIds<'_>,
) -> String {
    let from = source.attrs();
    let link = records.map_or_else(
        || " saveData=\"0\"".to_owned(),
        |rid| format!(" r:id=\"{}\"", escape_attr(rid)),
    );
    let mut out = format!(
        "{XML_HEADER}<pivotCacheDefinition xmlns=\"{}\" xmlns:r=\"{}\"{link} refreshOnLoad=\"1\" refreshedBy=\"nitro-xml\" createdVersion=\"6\" refreshedVersion=\"6\" minRefreshableVersion=\"3\" recordCount=\"{}\"><cacheSource type=\"worksheet\"><worksheetSource {from}/></cacheSource><cacheFields count=\"{}\">",
        ns::X,
        ns::R,
        cache.rows,
        cache.fields.len(),
    );
    for (f, field) in cache.fields.iter().enumerate() {
        if cache.is_calc(f) {
            out.push_str(&format!(
                "<cacheField name=\"{}\" numFmtId=\"0\" formula=\"{}\" databaseField=\"0\"/>",
                escape_attr(&field.name),
                escape_attr(&cache.calcs[f - cache.first_calc()].formula),
            ));
            continue;
        }
        let group = cache.groups.iter().find(|g| g.field == f);
        if let Some(g) = group.filter(|g| g.field != g.base) {
            out.push_str(&format!(
                "<cacheField name=\"{}\" numFmtId=\"0\" databaseField=\"0\">{}</cacheField>",
                escape_attr(&field.name),
                group_xml(cache, g, None, date1904)
            ));
            continue;
        }
        let fmt = if is_date_format(&field.num_fmt) {
            format_id(&field.num_fmt, ids).unwrap_or(14)
        } else {
            format_id(&field.num_fmt, ids).unwrap_or(0)
        };
        out.push_str(&format!(
            "<cacheField name=\"{}\" numFmtId=\"{fmt}\">{}{}</cacheField>",
            escape_attr(&field.name),
            shared_items(cache.data(f), lists(cache, axes, f), date1904),
            group.map_or_else(String::new, |g| {
                let larger = cache.groups.iter().filter(|o| o.base == f && o.field != f);
                group_xml(cache, g, larger.map(|o| o.field).max(), date1904)
            })
        ));
    }
    out.push_str("</cacheFields>");
    if let Some(id) = slicers {
        let ns = crate::slicer::NS_X14;
        out.push_str(&format!(
            "<extLst><ext uri=\"{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}\" xmlns:x14=\"{ns}\"><x14:pivotCacheDefinition pivotCacheId=\"{id}\"/></ext></extLst>"
        ));
    }
    out.push_str("</pivotCacheDefinition>");
    out
}

/// `pivotCacheRecords`: the rows, a pointer into the shared values or the value itself for each field.
pub fn records_xml(cache: &PivotCache, axes: &BTreeSet<usize>, date1904: bool) -> String {
    // A field of groups has no values of its own in a row.
    let columns: Vec<&CacheField> = (0..cache.columns()).map(|f| cache.data(f)).collect();
    let cells: Vec<(bool, Vec<String>)> = columns
        .iter()
        .enumerate()
        .map(|(f, field)| {
            let listed = lists(cache, axes, f);
            let own = field
                .items
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    if listed {
                        format!("<x v=\"{i}\"/>")
                    } else {
                        value_xml(v, date1904)
                    }
                })
                .collect();
            (listed, own)
        })
        .collect();
    let mut out = format!(
        "{XML_HEADER}<pivotCacheRecords xmlns=\"{}\" xmlns:r=\"{}\" count=\"{}\">",
        ns::X,
        ns::R,
        cache.rows
    );
    for r in 0..cache.rows {
        out.push_str("<r>");
        for (field, (_, own)) in columns.iter().zip(&cells) {
            out.push_str(&own[field.at[r] as usize]);
        }
        out.push_str("</r>");
    }
    out.push_str("</pivotCacheRecords>");
    out
}
