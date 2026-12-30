// SPDX-License-Identifier: MIT
//! Slicers of PivotTables (#1466): their buttons, and what pressing, adding and deleting one does to the PivotTables.
//!
//! The filter is the PivotTable's own (`PivotReport::hidden`), which the report's filter menu changes too, so the two
//! never disagree. A slicer can filter by a field that is on no axis: `PivotReport::sliced` keeps such a field's filter.

use std::collections::HashSet;

use nitro_xml_opc::edit::{ChangeKind, EditError, EditScope};
use serde_json::Value;

use crate::model::WorkbookSlice;
use crate::pivot::{pivot_covering, PivotTable};
use crate::pivot_engine::{ordered, CacheField, ItemOrder, PivotCache, PivotReport, PivotValue};
use crate::slicer::{pivots_of, PivotLink, Slicer, SlicerSource};
use crate::view::sheets_ref::AllSheetsRef;

use super::filter::SlicerValue;
use super::host::XlsxHost;
use super::pivots::{def_of, jobs_scope, put_all, rework, sharing, shown, Job};

/// A button of a PivotTable's slicer.
pub(crate) struct Item {
    /// Its place in the data's list of values.
    pub at: u32,
    pub button: SlicerValue,
}

/// Which items to offer: of groups of dates (January to December, before and after), the ones the data has.
fn real(field: &CacheField) -> Vec<bool> {
    let all = !field.in_order || field.at.is_empty();
    let mut out = vec![all; field.items.len()];
    if !all {
        for at in &field.at {
            out[*at as usize] = true;
        }
    }
    out
}

/// Which items of the field `f` have rows that the filters on the other fields leave.
fn with_rows(cache: &PivotCache, report: &PivotReport, f: usize) -> Vec<bool> {
    let field = &cache.fields[f];
    let others: Vec<(&[u32], Vec<bool>)> = report
        .hidden
        .iter()
        .filter(|(g, hidden)| **g != f && report.lists(**g) && !hidden.is_empty())
        .map(|(g, hidden)| {
            let other = &cache.fields[*g];
            let mut off = vec![false; other.items.len()];
            for v in hidden {
                if let Some(i) = other.find(v) {
                    off[i as usize] = true;
                }
            }
            (&other.at[..], off)
        })
        .collect();
    let mut out = vec![false; field.items.len()];
    for (row, item) in field.at.iter().enumerate() {
        if others.iter().all(|(at, off)| !off[at[row] as usize]) {
            out[*item as usize] = true;
        }
    }
    out
}

/// The buttons of a slicer, smallest first, and whether it filters. The file (`all`) lists the groups of dates that the
/// data doesn't have too.
pub(crate) fn items(
    book: &WorkbookSlice,
    sheets: AllSheetsRef<'_>,
    link: &PivotLink,
    all: bool,
) -> Option<(Vec<Item>, bool)> {
    let (sheet, at) = *pivots_of(sheets, link).first()?;
    let table: &PivotTable = &sheets.get(sheet)?.pivot_tables[at];
    let list = |field: &CacheField, state: &dyn Fn(u32) -> Option<(bool, bool)>| {
        let mut filtered = false;
        let mut out = Vec::new();
        for at in ordered(field, &ItemOrder::Ascending) {
            let Some((selected, data)) = state(at) else {
                continue;
            };
            filtered |= !selected;
            if data || !link.hide_no_data {
                out.push(Item {
                    at,
                    button: SlicerValue {
                        text: shown(book, field, &field.items[at as usize]),
                        selected,
                        data,
                    },
                });
            }
        }
        (out, filtered)
    };
    let (Ok(def), Some(cache)) = (&table.def, &table.cache) else {
        // Not worked out here yet: the buttons are as the file has them.
        let field = table.listed.get(&link.field)?;
        let real = real(field);
        return Some(list(field, &|at| {
            if !all && !real[at as usize] {
                return None;
            }
            let seen = link.seen.iter().find(|s| s.0 == at)?;
            Some((seen.1, seen.2))
        }));
    };
    let f = def.fields.iter().position(|n| *n == link.field)?;
    let field = cache.fields.get(f)?;
    let rows = with_rows(cache, &def.report, f);
    let mut off = vec![false; field.items.len()];
    for v in def.report.hidden.get(&f).into_iter().flatten() {
        if let Some(i) = field.find(v) {
            off[i as usize] = true;
        }
    }
    let real = real(field);
    Some(list(field, &|at| {
        (all || real[at as usize]).then(|| (!off[at as usize], rows[at as usize]))
    }))
}

/// A change to a report: the workbook, the field the slicer filters by, its place, and the report.
type Edit<'a> =
    &'a dyn Fn(&WorkbookSlice, &CacheField, usize, &mut PivotReport) -> Result<(), EditError>;

/// `change` made to the report of every PivotTable of `link`, which is worked out again with those that share its data.
fn jobs(
    host: &XlsxHost,
    link: &PivotLink,
    replace: bool,
    change: Edit<'_>,
) -> Result<Vec<Job>, EditError> {
    let linked = pivots_of(AllSheetsRef::Dense(&host.sheets), link);
    let mut out = Vec::new();
    let mut done: Vec<(usize, usize)> = Vec::new();
    for at in &linked {
        if done.contains(at) {
            continue;
        }
        let group = sharing(host, at.0, at.1);
        done.extend(&group);
        out.extend(rework(
            host,
            &group,
            &linked,
            replace,
            None,
            false,
            &|book, cache, report, _| {
                let f = cache.fields.iter().position(|c| c.name == link.field);
                let f = f.ok_or_else(|| {
                    EditError::refused(
                        "slicer_no_source",
                        format!(
                            "The PivotTable's data no longer has the field {}.",
                            link.field
                        ),
                    )
                })?;
                change(book, &cache.fields[f], f, report)
            },
        )?);
    }
    Ok(out)
}

/// The buttons named by `wanted` on and the others off; `None` turns all of them on.
fn press_jobs(
    host: &XlsxHost,
    link: &PivotLink,
    wanted: Option<&HashSet<String>>,
    replace: bool,
) -> Result<Vec<Job>, EditError> {
    jobs(host, link, replace, &|book, field, f, report| {
        report.sliced.insert(f);
        let real = real(field);
        let off: Vec<PivotValue> = wanted.map_or_else(Vec::new, |w| {
            let out =
                |(v, real): &(&PivotValue, &bool)| **real && !w.contains(&shown(book, field, v));
            let all = field.items.iter().zip(&real).filter(out);
            all.map(|(v, _)| v.clone()).collect()
        });
        if off.len() == real.iter().filter(|r| **r).count() && !off.is_empty() {
            return Err(EditError::refused(
                "pivot_nothing_shown",
                "At least one item has to stay checked.",
            ));
        }
        if off.is_empty() {
            report.hidden.remove(&f);
        } else {
            report.hidden.insert(f, off);
        }
        Ok(())
    })
}

/// A new slicer: the field is listed from now on, on an axis or not.
fn insert_jobs(
    host: &XlsxHost,
    table: (usize, usize),
    fields: &[String],
) -> Result<Vec<Job>, EditError> {
    let group = sharing(host, table.0, table.1);
    rework(
        host,
        &group,
        &[table],
        false,
        None,
        false,
        &|_, cache, report, _| {
            for (f, field) in cache.fields.iter().enumerate() {
                if fields.contains(&field.name) {
                    if cache.is_calc(f) {
                        return Err(EditError::refused(
                            "slicer_no_source",
                            format!("{} is a calculated field. A slicer filters by a column of the data.", field.name),
                        ));
                    }
                    report.sliced.insert(f);
                }
            }
            Ok(())
        },
    )
}

/// Without the slicer, a field on no axis no longer filters: nothing would show that it does.
fn delete_jobs(host: &XlsxHost, slicer: &Slicer) -> Result<Vec<Job>, EditError> {
    let Some(link) = slicer.pivot() else {
        return Ok(Vec::new());
    };
    let sheets = AllSheetsRef::Dense(&host.sheets);
    let mut alone = link.clone();
    alone.tables.retain(|t| {
        !host.slicers.list.iter().any(|s| {
            s.name != slicer.name
                && s.pivot()
                    .is_some_and(|l| l.field == link.field && l.tables.contains(t))
        })
    });
    let known = |(s, i): &(usize, usize)| host.sheets[*s].pivot_tables[*i].def.is_ok();
    if !pivots_of(sheets, &alone).iter().all(known) {
        return Ok(Vec::new());
    }
    jobs(host, &alone, false, &|_, _, f, report| {
        report.sliced.remove(&f);
        if !report.on_axis(f) {
            report.hidden.remove(&f);
        }
        Ok(())
    })
}

pub(super) fn press(
    host: &mut XlsxHost,
    link: &PivotLink,
    wanted: Option<&HashSet<String>>,
    args: &Value,
) -> Result<u32, EditError> {
    let jobs = press_jobs(host, link, wanted, args["replace"] == true);
    let sheet = pivots_of(AllSheetsRef::Dense(&host.sheets), link)
        .first()
        .map_or(0, |at| at.0 as u32);
    put_all(host, jobs)?;
    Ok(sheet)
}

pub(super) fn delete(host: &mut XlsxHost, slicer: &Slicer) -> Result<(), EditError> {
    let jobs = delete_jobs(host, slicer);
    put_all(host, jobs)
}

/// The PivotTable `insertSlicer` means, by its name (`pivot`) or a cell of it.
pub(super) fn named(host: &XlsxHost, args: &Value) -> Option<(usize, usize)> {
    let sheet = args["sheet"].as_u64()? as usize;
    let ws = host.sheets.get(sheet)?;
    let name = match args["pivot"].as_str() {
        Some(n) => n,
        None => {
            let at = |k: &str| u32::try_from(args[k].as_u64()?).ok();
            &pivot_covering(ws, at("row")?, at("col")?)?.name
        }
    };
    let at = ws
        .pivot_tables
        .iter()
        .position(|p| p.name.to_lowercase() == name.to_lowercase())?;
    Some((sheet, at))
}

/// The names `fields` have in the PivotTable at `table`, and what each new slicer filters.
fn links(
    host: &XlsxHost,
    table: (usize, usize),
    fields: &[&str],
) -> Result<Vec<PivotLink>, EditError> {
    let ws = &host.sheets[table.0];
    let p = &ws.pivot_tables[table.1];
    let def = def_of(p)?;
    fields
        .iter()
        .map(|f| {
            let same = |n: &&String| n.to_lowercase() == f.to_lowercase();
            let field = def.fields.iter().find(same).ok_or_else(|| {
                EditError::refused(
                    "slicer_invalid",
                    format!("{} has no field named {f}.", p.name),
                )
            })?;
            Ok(PivotLink {
                tables: vec![(ws.sheet_id, p.name.clone())],
                field: field.clone(),
                show_missing: true,
                ..PivotLink::default()
            })
        })
        .collect()
}

pub(super) fn insert(
    host: &mut XlsxHost,
    table: (usize, usize),
    fields: &[&str],
) -> Result<Vec<PivotLink>, EditError> {
    let links = links(host, table, fields)?;
    let names: Vec<String> = links.iter().map(|l| l.field.clone()).collect();
    let jobs = insert_jobs(host, table, &names);
    put_all(host, jobs)?;
    Ok(links)
}

/// The slicer that filters the PivotTable at (`sheet`, `index`) by the field `name`.
pub(super) fn by_field<'a>(
    host: &'a XlsxHost,
    (sheet, index): (usize, usize),
    name: &str,
) -> Option<&'a Slicer> {
    let ws = &host.sheets[sheet];
    let own = (ws.sheet_id, ws.pivot_tables[index].name.clone());
    host.slicers.list.iter().find(|s| {
        s.pivot()
            .is_some_and(|l| l.field == name && l.tables.contains(&own))
    })
}

/// Whether the PivotTable at (`sheet`, `index`) is one of several a slicer filters.
pub(super) fn shared(host: &XlsxHost, sheet: usize, index: usize) -> bool {
    let ws = &host.sheets[sheet];
    let own = (ws.sheet_id, ws.pivot_tables[index].name.clone());
    let mut links = host.slicers.list.iter().filter_map(Slicer::pivot);
    links.any(|l| l.tables.len() > 1 && l.tables.contains(&own))
}

/// The PivotTable `was` of a sheet has another name, or is gone: its slicers follow.
pub(super) fn renamed(host: &mut XlsxHost, sheet_id: u32, was: &str, now: Option<&str>) {
    let mut changed = false;
    host.slicers.list.retain_mut(|s| {
        let SlicerSource::Pivot(link) = &mut s.source else {
            return true;
        };
        let Some(at) = link
            .tables
            .iter()
            .position(|t| t.0 == sheet_id && t.1 == was)
        else {
            return true;
        };
        changed = true;
        match now {
            Some(name) => name.clone_into(&mut link.tables[at].1),
            None => {
                link.tables.remove(at);
            }
        }
        !link.tables.is_empty()
    });
    if changed {
        host.refresh_slicers();
    }
}

/// What Undo keeps for a slicer command that changes PivotTables too; `None` for any other.
pub(crate) fn op_scope(
    host: &XlsxHost,
    id: &str,
    args: &Value,
) -> Result<Option<(ChangeKind, Vec<EditScope>)>, EditError> {
    let slicer = match id {
        "setSlicerItems" | "deleteSlicer" => args["name"].as_str().and_then(|n| host.slicer(n)),
        "deleteChart" => {
            let id = args["id"].as_u64().and_then(|n| u32::try_from(n).ok());
            id.and_then(|id| host.slicer_by_id(id))
        }
        "insertSlicer" => {
            // Refusals are the command's own to give.
            let Some(table) = args["table"].is_null().then(|| named(host, args)).flatten() else {
                return Ok(None);
            };
            let fields = super::slicers::fields_of(args)?;
            let links = links(host, table, &fields)?;
            let names: Vec<String> = links.into_iter().map(|l| l.field).collect();
            return jobs_scope(host, &|| insert_jobs(host, table, &names)).map(Some);
        }
        _ => return Ok(None),
    };
    let Some((slicer, link)) = slicer.and_then(|s| Some((s, s.pivot()?))) else {
        return Ok(None);
    };
    if id == "setSlicerItems" {
        let wanted = super::slicers::wanted(host, slicer, args)?;
        let replace = args["replace"] == true;
        return jobs_scope(host, &|| press_jobs(host, link, wanted.as_ref(), replace)).map(Some);
    }
    jobs_scope(host, &|| delete_jobs(host, slicer)).map(Some)
}
