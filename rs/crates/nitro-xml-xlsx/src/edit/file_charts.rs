// SPDX-License-Identifier: MIT
//! Charts that came with the file, edited like the ones made here (#1466): moved, resized, given another type, look, title
//! or source range, and deleted, with the same commands (`setChartBox`, `setChartLook`, ...) and one undo step each.
//!
//! Such a chart carries formatting this editor does not model, so nothing is rebuilt: its part's text is changed in place
//! ([`nitro_xml_opc::chart::change_chart`]), and save writes back only the parts and anchors that changed.

use std::collections::BTreeSet;

use nitro_xml_opc::chart::{
    change_chart, describe_chart, set_chart_cells, ChartCells, ChartChange, ChartData,
    ChartDataSeries,
};
use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use crate::address::{format_range, parse_range};
use crate::model::{ActiveWorksheet, CellRange, DrawingAnchor, DrawingObject};
use crate::view::anchors::anchor_to_pixel_box;

use super::chart::{self, ChartRef, SESSION_PART_PREFIX};
use super::chart_refs::{formula_spans, name_at_open, xml_unescape};
use super::host::XlsxHost;

/// Ids from here on are charts of the file, in the order the sheets hold them; the ones below were made here.
pub const FILE_CHART_ID: u32 = 1_000_000_000;

/// The charts the file came with.
#[derive(Debug, Clone, Default)]
pub struct FileCharts {
    /// Part and anchor as opened; the position gives the id.
    opened: Vec<(String, DrawingAnchor)>,
    /// Deleted ones, with the id of their sheet and their place among its drawings, for Undo.
    removed: Vec<(u32, usize, DrawingObject)>,
    /// Parts a command has changed at some time: save compares these with the file.
    changed: BTreeSet<String>,
}

fn part_of(d: &DrawingObject) -> Option<&str> {
    match d {
        DrawingObject::Chart { part_name, .. } if !part_name.starts_with(SESSION_PART_PREFIX) => {
            Some(part_name)
        }
        _ => None,
    }
}

impl FileCharts {
    pub fn of(sheets: &[ActiveWorksheet]) -> Self {
        let opened = sheets
            .iter()
            // A chart sheet's chart fills its sheet: there is nothing to pick up and move.
            .filter(|s| !s.is_chart_sheet())
            .flat_map(|s| &s.drawings)
            .filter_map(|d| Some((part_of(d)?.to_owned(), d.anchor().clone())))
            .collect();
        Self {
            opened,
            ..Self::default()
        }
    }

    pub(crate) fn is_changed(&self, part: &str) -> bool {
        self.changed.contains(part)
    }

    /// Parts of the charts deleted from the sheet `sheet_id`.
    pub(crate) fn removed_from(&self, sheet_id: u32) -> Vec<&str> {
        self.removed
            .iter()
            .filter(|(s, _, _)| *s == sheet_id)
            .filter_map(|(_, _, d)| part_of(d))
            .collect()
    }

    /// The anchor `part` was opened with.
    pub(crate) fn anchor_at_open(&self, part: &str) -> Option<&DrawingAnchor> {
        self.opened.iter().find(|(p, _)| p == part).map(|(_, a)| a)
    }
}

pub fn is_file_chart(id: u32) -> bool {
    (FILE_CHART_ID..super::slicers::SLICER_ID).contains(&id)
}

fn refused(message: String) -> EditError {
    let code = ["chart_not_editable", "chart_data_linked"]
        .into_iter()
        .find(|c| message.starts_with(c))
        .unwrap_or("chart_bad_argument");
    let text = message
        .strip_prefix(code)
        .and_then(|m| m.strip_prefix(": "))
        .unwrap_or(&message);
    EditError::refused(code, text.to_owned())
}

fn no_change(message: &str) -> EditError {
    EditError::refused("chart_no_change", message.to_owned())
}

impl XlsxHost {
    /// The id commands know the chart drawn from `part` by.
    pub fn chart_id_of(&self, part: &str) -> Option<u32> {
        if let Some(id) = part.strip_prefix(SESSION_PART_PREFIX) {
            return id.parse().ok();
        }
        let at = self
            .file_charts
            .opened
            .iter()
            .position(|(p, _)| p == part)?;
        Some(FILE_CHART_ID + at as u32)
    }

    /// The part name the chart `id` is drawn under; `None` when it isn't in the workbook (any more).
    pub fn chart_part(&self, id: u32) -> Option<String> {
        if super::slicers::is_slicer(id) {
            let s = self.slicer_by_id(id).filter(|s| self.slicer_is_live(s))?;
            return Some(crate::render::slicer_key(&s.name));
        }
        if is_file_chart(id) {
            let (part, _) = self.file_charts.opened.get((id - FILE_CHART_ID) as usize)?;
            find(self, id).ok()?;
            return Some(part.clone());
        }
        self.charts
            .iter()
            .find(|c| c.id == id)
            .map(chart::InsertedChart::session_part)
    }

    /// The box of chart `id` in pixels at 100% zoom, whoever made it.
    pub fn any_chart_box(&self, id: u32) -> Option<(i64, i64, i64, i64)> {
        if super::slicers::is_slicer(id) {
            return self.slicer_box(self.slicer_by_id(id)?);
        }
        if !is_file_chart(id) {
            return self.chart_box_px(self.charts.iter().find(|c| c.id == id)?);
        }
        let (si, di) = find(self, id).ok()?;
        let sheet = &self.sheets[si];
        let b = anchor_to_pixel_box(sheet.drawings[di].anchor(), &chart::metrics_100(sheet));
        Some((b.x.into(), b.y.into(), b.w.into(), b.h.into()))
    }

    /// After Undo or Redo: the charts of the file that `present` names are on their sheets, the others are not.
    pub(crate) fn settle_file_charts(&mut self, present: impl Fn(&str) -> bool) {
        let back: Vec<_> = {
            let (back, gone) = std::mem::take(&mut self.file_charts.removed)
                .into_iter()
                .partition(|(_, _, d)| part_of(d).is_some_and(&present));
            self.file_charts.removed = gone;
            back
        };
        // The last one deleted goes back first: the places were counted without it.
        for (sheet_id, at, drawing) in back.into_iter().rev() {
            if let Some(si) = self.sheet_index_by_id(sheet_id) {
                let list = &mut self.sheets[si].drawings;
                list.insert(at.min(list.len()), drawing);
            }
        }
        for sheet in &mut self.sheets {
            let known = &self.file_charts.opened;
            while let Some(at) = sheet.drawings.iter().position(|d| {
                part_of(d).is_some_and(|p| !present(p) && known.iter().any(|(k, _)| k == p))
            }) {
                let gone = sheet.drawings.remove(at);
                self.file_charts.removed.push((sheet.sheet_id, at, gone));
            }
        }
    }
}

/// The sheet and the drawing of chart `id`.
fn find(host: &XlsxHost, id: u32) -> Result<(usize, usize), EditError> {
    let part = host
        .file_charts
        .opened
        .get(id.wrapping_sub(FILE_CHART_ID) as usize)
        .map(|(p, _)| p.as_str());
    host.sheets
        .iter()
        .enumerate()
        .find_map(|(si, s)| {
            let di = s.drawings.iter().position(|d| part_of(d) == part)?;
            Some((si, di))
        })
        .filter(|_| part.is_some())
        .ok_or_else(|| chart::not_found(id))
}

fn xml_of(host: &XlsxHost, id: u32) -> Result<(usize, usize, &str), EditError> {
    let (si, di) = find(host, id)?;
    match &host.sheets[si].drawings[di] {
        DrawingObject::Chart { chart_xml, .. } => Ok((si, di, chart_xml)),
        _ => Err(chart::not_found(id)),
    }
}

fn touched(host: &mut XlsxHost, sheet: usize, drawing: usize) -> u32 {
    if let Some(part) = part_of(&host.sheets[sheet].drawings[drawing]) {
        host.file_charts.changed.insert(part.to_owned());
    }
    host.dirty_sheets.insert(sheet as u32);
    sheet as u32
}

fn put_xml(host: &mut XlsxHost, (si, di): (usize, usize), xml: String) -> u32 {
    if let DrawingObject::Chart { chart_xml, .. } = &mut host.sheets[si].drawings[di] {
        *chart_xml = xml;
    }
    touched(host, si, di)
}

/// Move or resize it to a box in pixels at 100% zoom; how it follows its cells stays as the file has it.
pub(super) fn set_box(
    host: &mut XlsxHost,
    id: u32,
    (x, y, w, h): (i64, i64, i64, i64),
) -> Result<u32, EditError> {
    let (si, di) = find(host, id)?;
    let next = chart::anchor_for_box(&host.sheets[si], x, y, w, h);
    if let DrawingObject::Chart { anchor, .. } = &mut host.sheets[si].drawings[di] {
        *anchor = DrawingAnchor {
            edit_as: anchor.edit_as,
            ..next
        };
    }
    Ok(touched(host, si, di))
}

/// Put back the anchor a drag showed over the real one, without an edit.
pub fn restore_anchor(host: &mut XlsxHost, id: u32, was: &DrawingAnchor) {
    if let Ok((si, di)) = find(host, id) {
        if let DrawingObject::Chart { anchor, .. } = &mut host.sheets[si].drawings[di] {
            anchor.clone_from(was);
        }
    }
}

/// Its type, title, legend, labels, gridlines or axis titles.
pub(super) fn change(host: &mut XlsxHost, id: u32, change: &ChartChange) -> Result<u32, EditError> {
    let (si, di, xml) = xml_of(host, id)?;
    let same = "The chart already looks like that.";
    if let (Some(kind), Ok(now)) = (&change.kind, describe_chart(xml)) {
        let only = ChartChange {
            kind: change.kind.clone(),
            ..ChartChange::default()
        };
        if now["kind"] == kind.as_str() && *change == only {
            return Err(no_change(same));
        }
    }
    let next = change_chart(xml, change).map_err(refused)?;
    if next == *xml {
        return Err(no_change(same));
    }
    Ok(put_xml(host, (si, di), next))
}

/// Select Data: `A1:C6` of the chart's own sheet, or `Sheet2!A1:C6`, read as Insert Chart reads a range.
pub(super) fn set_range(
    host: &mut XlsxHost,
    id: u32,
    range: &str,
    by_rows: Option<bool>,
) -> Result<u32, EditError> {
    let (si, di, xml) = xml_of(host, id)?;
    if crate::render::is_pivot_chart(xml) {
        return Err(EditError::refused(
            "chart_data_linked",
            "This chart shows a PivotTable. Change the PivotTable, and the chart follows.",
        ));
    }
    let (name, cells) = match range.rsplit_once('!') {
        Some((name, cells)) => (
            Some(name.trim().trim_matches('\'').replace("''", "'")),
            cells,
        ),
        None => (None, range),
    };
    let from = match &name {
        None => si,
        Some(n) => host
            .sheets
            .iter()
            .position(|s| s.name.to_lowercase() == n.to_lowercase())
            .ok_or_else(|| {
                EditError::refused("chart_bad_range", format!("There is no sheet {n}."))
            })?,
    };
    let sheet = &host.sheets[from];
    let (cat, series) = chart::plotted(sheet, &cells.replace('$', ""), by_rows)?;
    // The part names sheets as the file was opened; save puts the new names in.
    let named = name_at_open(host, from);
    let formula = |r: &ChartRef| chart::ref_formula(&named, r);
    let rows = |r: &ChartRef| chart::cells_of(r);
    let text = |(row, col): (u32, u32)| chart::text_at(sheet, row, col).unwrap_or_default();
    let count = series.iter().map(|s| rows(&s.values).len()).max();
    let data = ChartData {
        categories: match &cat {
            Some(c) => rows(c).into_iter().map(text).collect(),
            None => (1..=count.unwrap_or(0)).map(|i| i.to_string()).collect(),
        },
        series: series
            .iter()
            .enumerate()
            .map(|(k, s)| ChartDataSeries {
                name: s
                    .name
                    .as_ref()
                    .and_then(|r| rows(r).first().copied())
                    .map_or_else(|| format!("Series{}", k + 1), text),
                values: rows(&s.values)
                    .into_iter()
                    .map(|(row, col)| chart::number_at(sheet, row, col))
                    .collect(),
            })
            .collect(),
    };
    let cells = ChartCells {
        categories: cat.as_ref().map(formula),
        series: series
            .iter()
            .map(|s| (s.name.as_ref().map(formula), formula(&s.values)))
            .collect(),
    };
    let next = set_chart_cells(xml, &data, &cells).map_err(refused)?;
    if next == *xml {
        return Err(no_change("The chart already reads those cells."));
    }
    Ok(put_xml(host, (si, di), next))
}

pub(super) fn delete(host: &mut XlsxHost, id: u32) -> Result<u32, EditError> {
    let (si, di) = find(host, id)?;
    touched(host, si, di);
    let gone = host.sheets[si].drawings.remove(di);
    let sheet_id = host.sheets[si].sheet_id;
    host.file_charts.removed.push((sheet_id, di, gone));
    Ok(si as u32)
}

/// The box around every cell the chart reads, named with its sheet when that isn't the chart's own. `None` when they are
/// on several sheets, or the chart reads something other than plain ranges.
fn source_of(host: &XlsxHost, own: usize, xml: &str) -> Option<String> {
    let mut all: Option<(String, CellRange)> = None;
    for (a, b) in formula_spans(xml).ok()? {
        let formula = xml_unescape(&xml[a..b])?;
        let (sheet, cells) = formula.rsplit_once('!')?;
        let sheet = sheet.trim_matches('\'').replace("''", "'");
        let r = parse_range(&cells.replace('$', ""))?;
        all = Some(match all {
            None => (sheet, r),
            Some((s, _)) if s != sheet => return None,
            Some((s, mut u)) => {
                u.start.row = u.start.row.min(r.start.row);
                u.start.col = u.start.col.min(r.start.col);
                u.end.row = u.end.row.max(r.end.row);
                u.end.col = u.end.col.max(r.end.col);
                (s, u)
            }
        });
    }
    let (sheet, range) = all?;
    let from = (0..host.sheets.len()).find(|i| name_at_open(host, *i) == sheet)?;
    let cells = format_range(&range);
    Some(if from == own {
        cells
    } else {
        format!("{}!{cells}", chart::quote_sheet(&host.sheets[from].name))
    })
}

/// Which way the series run: the longest formula is a series' values or the categories beside them.
fn series_in(xml: &str) -> &'static str {
    let all: Vec<CellRange> = formula_spans(xml)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(a, b)| {
            let formula = xml_unescape(&xml[a..b])?;
            let cells = formula.rsplit_once('!')?.1.replace('$', "");
            parse_range(&cells)
        })
        .collect();
    chart::series_in(all.iter())
}

impl XlsxHost {
    /// What the chart menu, the Chart Design tab and `getContent()` tell of chart `id`: its type, title, legend side,
    /// labels, gridlines and axis titles, the cells it reads and its sheet.
    pub fn describe_chart(&self, id: u32) -> Option<Value> {
        let told = |xml: &str| describe_chart(xml).unwrap_or_else(|_| json!({}));
        let (sheet, mut out) = if is_file_chart(id) {
            let (si, _, xml) = xml_of(self, id).ok()?;
            let mut out = told(xml);
            out["range"] = source_of(self, si, xml).into();
            out["seriesIn"] = series_in(xml).into();
            (Some(si), out)
        } else {
            let chart = self.charts.iter().find(|c| c.id == id)?;
            let sheet = self.sheet_index_by_id(chart.sheet_id);
            let mut out = sheet.and_then(|i| self.sheets.get(i)).map_or_else(
                || json!({}),
                |s| told(&chart::chart_space_xml(&self.sheets, s, chart)),
            );
            out["kind"] = chart.kind.as_str().into();
            out["range"] = chart.source_range().map(|r| format_range(&r)).into();
            let values = chart.series.iter().filter_map(|s| match &s.values {
                ChartRef::At(range) | ChartRef::On(_, range) => Some(range),
                ChartRef::Lost => None,
            });
            out["seriesIn"] = chart::series_in(values).into();
            out["title"] = chart.title.clone().into();
            (sheet, out)
        };
        out["id"] = id.into();
        out["sheet"] = sheet.into();
        Some(out)
    }

    /// The ids of the charts on the sheet at `index`, bottom to top.
    pub fn chart_ids(&self, index: usize) -> Vec<u32> {
        let list = self.sheets.get(index).map_or(&[][..], |s| &s.drawings);
        list.iter()
            .filter_map(|d| match d {
                DrawingObject::Chart { part_name, .. } => self.chart_id_of(part_name),
                _ => None,
            })
            .collect()
    }
}
