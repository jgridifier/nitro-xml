// SPDX-License-Identifier: MIT
//! Formulas > Trace Precedents / Trace Dependents: the arrows, one level further with each press (#1466). They belong to
//! the view: nothing is saved, and an arrow is gone once the formula it explains has changed or moved.

use std::collections::{HashSet, VecDeque};

use crate::edit::XlsxHost;
use crate::formula::CalcEngine;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCellValue};

/// More arrows than this in one press is a wall of ink, not an answer.
pub const MAX_ARROWS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Sheet of the formula, its cell and its text when the arrow was drawn.
    pub sheet: u32,
    pub cell: CellAddress,
    formula: String,
    /// What it reads: a cell or a range.
    pub from_sheet: u32,
    pub from: CellRange,
}

#[derive(Debug, Clone, Default)]
pub struct Trace {
    links: Vec<Link>,
}

/// One arrow on a sheet. An end on another sheet is drawn as a small sheet beside the cell on this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrow {
    pub from: Option<CellRange>,
    pub to: Option<CellAddress>,
    /// The cell read holds an error: the arrow is red, as in Excel.
    pub error: bool,
}

fn formula_at(sheet: &ActiveWorksheet, at: CellAddress) -> Option<&str> {
    sheet.cells[sheet.find_cell_pos(at.row, at.col)?]
        .formula
        .as_deref()
}

fn one(at: CellAddress) -> CellRange {
    CellRange { start: at, end: at }
}

impl Trace {
    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    pub fn clear(&mut self) {
        self.links.clear();
    }

    /// Draw the next level of what `at` reads (`precedents`) or of what reads it. Returns how many arrows were added:
    /// 0 when there is nothing further.
    pub fn extend(
        &mut self,
        host: &XlsxHost,
        engine: &CalcEngine,
        sheet: u32,
        at: CellAddress,
        precedents: bool,
    ) -> usize {
        self.links.retain(|l| l.holds(host));
        let mut level: VecDeque<(u32, CellRange)> = VecDeque::from([(sheet, one(at))]);
        let mut seen: HashSet<(u32, u32, u32, u32, u32)> = HashSet::new();
        while !level.is_empty() {
            let mut next = VecDeque::new();
            let mut added = 0;
            for (s, range) in level {
                let r = (
                    s,
                    range.start.row,
                    range.start.col,
                    range.end.row,
                    range.end.col,
                );
                if !seen.insert(r) {
                    continue;
                }
                for link in links_of(host, engine, s, &range, precedents) {
                    next.push_back(if precedents {
                        (link.from_sheet, link.from.clone())
                    } else {
                        (link.sheet, one(link.cell))
                    });
                    if added < MAX_ARROWS && !self.links.contains(&link) {
                        self.links.push(link);
                        added += 1;
                    }
                }
            }
            if added > 0 {
                return added;
            }
            level = next;
        }
        0
    }

    /// The arrows to draw on `sheet` now.
    pub fn arrows(&self, host: &XlsxHost, sheet: u32) -> Vec<Arrow> {
        self.links
            .iter()
            .filter(|l| (l.sheet == sheet || l.from_sheet == sheet) && l.holds(host))
            .map(|l| Arrow {
                from: (l.from_sheet == sheet).then(|| l.from.clone()),
                to: (l.sheet == sheet).then_some(l.cell),
                error: l.from.start == l.from.end
                    && host.sheets.get(l.from_sheet as usize).is_some_and(|s| {
                        s.find_cell_pos(l.from.start.row, l.from.start.col)
                            .is_some_and(|i| matches!(s.cells[i].value, DumpCellValue::Error(_)))
                    }),
            })
            .collect()
    }
}

impl Link {
    fn holds(&self, host: &XlsxHost) -> bool {
        host.sheets
            .get(self.sheet as usize)
            .and_then(|s| formula_at(s, self.cell))
            == Some(self.formula.as_str())
    }
}

/// The links between `range` and the cells its formulas read, or the formulas that read it.
fn links_of(
    host: &XlsxHost,
    engine: &CalcEngine,
    sheet: u32,
    range: &CellRange,
    precedents: bool,
) -> Vec<Link> {
    let link = |s: u32, cell: CellAddress, from_sheet: u32, from: CellRange| -> Option<Link> {
        let formula = formula_at(host.sheets.get(s as usize)?, cell)?.to_owned();
        Some(Link {
            sheet: s,
            cell,
            formula,
            from_sheet,
            from,
        })
    };
    if !precedents {
        return engine
            .dependent_areas(sheet, std::slice::from_ref(range), false)
            .into_iter()
            .take(MAX_ARROWS)
            .filter_map(|(s, r)| link(s, r.start, sheet, range.clone()))
            .collect();
    }
    let Some(grid) = host.sheets.get(sheet as usize) else {
        return Vec::new();
    };
    let single = range.start == range.end;
    let formulas: Vec<CellAddress> = if single {
        vec![range.start]
    } else {
        // Each formula inside a range that was read is a formula of its own.
        grid.cells
            .iter()
            .filter(|c| {
                c.formula.is_some()
                    && (range.start.row..=range.end.row).contains(&c.row)
                    && (range.start.col..=range.end.col).contains(&c.col)
            })
            .map(|c| CellAddress {
                row: c.row,
                col: c.col,
            })
            .take(MAX_ARROWS)
            .collect()
    };
    formulas
        .into_iter()
        .flat_map(|cell| {
            engine
                .precedent_areas(sheet, &[one(cell)], false)
                .into_iter()
                .filter_map(move |(s, r)| link(sheet, cell, s, r))
        })
        .take(MAX_ARROWS)
        .collect()
}
