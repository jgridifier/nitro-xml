// SPDX-License-Identifier: MIT
//! Formula reference scan used to mark dependents stale (no recalculation in E1).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use regex::Regex;
use std::sync::OnceLock;

use crate::address::parse_address;
use crate::model::{CellRange, DumpCell};

#[derive(Debug)]
pub struct FormulaRef {
    pub sheet_name: Option<String>,
    pub range: CellRange,
}

pub fn formula_refs(formula: &str) -> Vec<FormulaRef> {
    let blanked = blank_strings(formula);
    let mut out = Vec::new();
    for caps in cell_ref_re().captures_iter(&blanked) {
        let start = caps.get(0).map(|m| m.start()).unwrap_or(0);
        if start > 0 {
            let prev = blanked[..start].chars().next_back();
            if prev.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                continue;
            }
        }
        let sheet = caps
            .get(1)
            .map(|m| m.as_str().replace("''", "'"))
            .or_else(|| caps.get(2).map(|m| m.as_str().to_owned()));
        let Some(start_addr) = caps.get(3).and_then(|m| parse_address(m.as_str())) else {
            continue;
        };
        let end_addr = caps
            .get(4)
            .and_then(|m| parse_address(m.as_str()))
            .unwrap_or(start_addr);
        out.push(FormulaRef {
            sheet_name: sheet,
            range: CellRange {
                start: start_addr,
                end: end_addr,
            },
        });
    }
    out
}

/// Parsed references per formula text. Edits re-run the stale scan on every keystroke; the
/// regex pass is the expensive part and a formula's references never change, so they are
/// parsed once per distinct text.
#[derive(Debug, Default, Clone)]
pub struct RefCache(HashMap<String, Arc<[FormulaRef]>>);

impl RefCache {
    fn refs(&mut self, formula: &str) -> Arc<[FormulaRef]> {
        if let Some(hit) = self.0.get(formula) {
            return Arc::clone(hit);
        }
        let parsed: Arc<[FormulaRef]> = formula_refs(formula).into();
        self.0.insert(formula.to_owned(), Arc::clone(&parsed));
        parsed
    }

    /// Drop every entry and give the memory back.
    pub fn clear(&mut self) {
        self.0 = HashMap::new();
    }

    /// Drop entries once the cache holds far more texts than the workbook has formulas.
    fn trim(&mut self, live: usize) {
        if self.0.len() > live.saturating_mul(2) + 64 {
            self.0.clear();
        }
    }
}

/// Formula cells (sheet, row, col) that are edited themselves or read an edited cell. With
/// `table`, the scan also leaves behind what it read, so the next edit need not repeat it.
pub fn stale_formula_cells<'a>(
    cache: &mut RefCache,
    sheet_names: &[&str],
    formulas: impl Iterator<Item = (u32, u32, u32, &'a str)>,
    precedents: &BTreeSet<(u32, u32, u32)>,
    mut table: Option<&mut StaleTable>,
) -> BTreeSet<(u32, u32, u32)> {
    let mut stale = BTreeSet::new();
    let mut live = 0;
    if let Some(table) = table.as_deref_mut() {
        table.reset();
    }
    for (sheet, row, col, formula) in formulas {
        live += 1;
        if let Some(table) = table.as_deref_mut() {
            table.push(cache, sheet_names, (sheet, row, col), formula);
        }
        let edited = precedents.contains(&(sheet, row, col));
        if edited
            || cache
                .refs(formula)
                .iter()
                .any(|r| ref_hits(sheet_names, sheet, r, precedents))
        {
            stale.insert((sheet, row, col));
        }
    }
    cache.trim(live);
    if let Some(table) = table {
        table.complete();
    }
    stale
}

const LAST_COL: u32 = u16::MAX as u32;

/// One reference of a formula, its sheet already resolved to an index.
#[derive(Debug, Clone, Copy)]
struct TableRef {
    sheet: u32,
    rows: (u32, u32),
    /// A column number has 14 bits.
    cols: (u16, u16),
}

#[derive(Debug, Clone, Copy)]
struct TableFormula {
    at: (u32, u32, u32),
    first: u32,
    count: u32,
    alive: bool,
}

/// A cell `(sheet, row, col)` and the formula it holds after an undo or redo, if any.
pub type RestoredFormula = ((u32, u32, u32), Option<String>);

/// What every formula reads, flat, so the formulas that read one edited cell are found with a
/// pass over compact records rather than a regex scan of every formula's text. It is only as
/// current as the last [`Self::push`] / [`Self::replace`]: whatever changes formulas without
/// going through those must [`Self::reset`] it.
#[derive(Debug, Default, Clone)]
pub struct StaleTable {
    formulas: Vec<TableFormula>,
    refs: Vec<TableRef>,
    complete: bool,
    /// Where an incremental build stopped: the sheet and the cell index within it.
    cursor: (usize, usize),
}

impl StaleTable {
    /// Whether the table covers every formula.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Whether a build was begun and not finished.
    pub fn is_partial(&self) -> bool {
        !self.complete && self.cursor != (0, 0)
    }

    /// Forget everything; the next scan rebuilds it.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn complete(&mut self) {
        self.complete = true;
    }

    fn push(&mut self, cache: &mut RefCache, names: &[&str], at: (u32, u32, u32), formula: &str) {
        let found = cache.refs(formula);
        self.push_refs(names, at, &found);
    }

    fn push_refs(&mut self, names: &[&str], at: (u32, u32, u32), refs: &[FormulaRef]) {
        let first = self.refs.len() as u32;
        for found in refs {
            let sheet = match &found.sheet_name {
                Some(name) => match names.iter().position(|n| n.eq_ignore_ascii_case(name)) {
                    Some(index) => index as u32,
                    None => continue,
                },
                None => at.0,
            };
            let (start, end) = (found.range.start, found.range.end);
            self.refs.push(TableRef {
                sheet,
                rows: (start.row.min(end.row), start.row.max(end.row)),
                cols: (
                    start.col.min(end.col).min(LAST_COL) as u16,
                    start.col.max(end.col).min(LAST_COL) as u16,
                ),
            });
        }
        self.formulas.push(TableFormula {
            at,
            first,
            count: self.refs.len() as u32 - first,
            alive: true,
        });
    }

    /// Continue an incremental build over the cells of each sheet until `deadline`. Returns
    /// whether the table is now complete.
    pub fn build_step<'a>(
        &mut self,
        cache: &mut RefCache,
        names: &[&str],
        sheets: usize,
        cells_of: impl Fn(usize) -> &'a [DumpCell],
        deadline_ms: f64,
    ) -> bool {
        if self.cursor == (0, 0) && self.formulas.is_empty() {
            let count: usize = (0..sheets)
                .map(|sheet| {
                    cells_of(sheet)
                        .iter()
                        .filter(|c| c.formula.is_some())
                        .count()
                })
                .sum();
            self.formulas.reserve(count);
            self.refs.reserve(count.saturating_mul(2));
        }
        while self.cursor.0 < sheets {
            let sheet = self.cursor.0;
            let cells = cells_of(sheet);
            while self.cursor.1 < cells.len() {
                let cell = &cells[self.cursor.1];
                self.cursor.1 += 1;
                if let Some(formula) = cell.formula.as_deref() {
                    self.push_refs(
                        names,
                        (sheet as u32, cell.row, cell.col),
                        &formula_refs(formula),
                    );
                }
                if self.cursor.1.is_multiple_of(2048) && crate::clock::now_ms() >= deadline_ms {
                    return false;
                }
            }
            self.cursor = (sheet + 1, 0);
        }
        // The build parsed straight into the table, not through the cache (a parse of every
        // formula in the workbook held there doubled the table's cost).
        cache.clear();
        // The table grew by doubling and is kept as long as the workbook is open.
        self.refs.shrink_to_fit();
        self.complete = true;
        true
    }

    /// The formula at `at` is now `formula` (or gone). Call only on a complete table.
    pub fn replace(
        &mut self,
        cache: &mut RefCache,
        names: &[&str],
        at: (u32, u32, u32),
        formula: Option<&str>,
    ) {
        for old in &mut self.formulas {
            if old.alive && old.at == at {
                old.alive = false;
            }
        }
        if let Some(formula) = formula {
            self.push(cache, names, at, formula);
        }
        // Dead records pile up one per formula edit; drop them once they outnumber the live.
        let dead = self.formulas.iter().filter(|f| !f.alive).count();
        if dead > 1024 && dead * 2 > self.formulas.len() {
            self.compact();
        }
    }

    /// [`Self::replace`] for many cells in one pass over the table (an undo restores a block of cells at once).
    pub fn replace_many(
        &mut self,
        cache: &mut RefCache,
        names: &[&str],
        cells: &[RestoredFormula],
    ) {
        let at: std::collections::HashSet<(u32, u32, u32)> =
            cells.iter().map(|(at, _)| *at).collect();
        for old in &mut self.formulas {
            if old.alive && at.contains(&old.at) {
                old.alive = false;
            }
        }
        for (at, formula) in cells {
            if let Some(formula) = formula {
                self.push(cache, names, *at, formula);
            }
        }
        let dead = self.formulas.iter().filter(|f| !f.alive).count();
        if dead > 1024 && dead * 2 > self.formulas.len() {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let mut refs = Vec::with_capacity(self.refs.len());
        let mut formulas = Vec::with_capacity(self.formulas.len());
        for old in self.formulas.iter().filter(|f| f.alive) {
            let first = refs.len() as u32;
            refs.extend_from_slice(
                &self.refs[old.first as usize..(old.first + old.count) as usize],
            );
            formulas.push(TableFormula { first, ..*old });
        }
        self.refs = refs;
        self.formulas = formulas;
    }

    /// Every formula that reads any of the cells in `cells`, in one pass over the table (a pasted block).
    pub fn readers_of_many(
        &self,
        cells: &BTreeSet<(u32, u32, u32)>,
        out: &mut Vec<(u32, u32, u32)>,
    ) {
        if cells.is_empty() {
            return;
        }
        // The block's bounds on each sheet, so most references are ruled out without a set lookup.
        let mut bounds: BTreeMap<u32, (u32, u32, u32, u32)> = BTreeMap::new();
        for &(sheet, row, col) in cells {
            let b = bounds.entry(sheet).or_insert((row, row, col, col));
            b.0 = b.0.min(row);
            b.1 = b.1.max(row);
            b.2 = b.2.min(col);
            b.3 = b.3.max(col);
        }
        for formula in self.formulas.iter().filter(|f| f.alive) {
            let refs = &self.refs[formula.first as usize..(formula.first + formula.count) as usize];
            if refs.iter().any(|r| {
                let Some(&(r0, r1, c0, c1)) = bounds.get(&r.sheet) else {
                    return false;
                };
                let cols = (u32::from(r.cols.0), u32::from(r.cols.1));
                if r.rows.1 < r0 || r1 < r.rows.0 || cols.1 < c0 || c1 < cols.0 {
                    return false;
                }
                let (lo, hi) = (r.rows.0.max(r0), r.rows.1.min(r1));
                cells
                    .range((r.sheet, lo, 0)..=(r.sheet, hi, u32::MAX))
                    .any(|&(_, _, col)| cols.0 <= col && col <= cols.1)
            }) {
                out.push(formula.at);
            }
        }
    }

    /// Every formula that reads the cell `at`.
    pub fn readers_of(&self, at: (u32, u32, u32), out: &mut Vec<(u32, u32, u32)>) {
        let (sheet, row, col) = at;
        for formula in self.formulas.iter().filter(|f| f.alive) {
            let refs = &self.refs[formula.first as usize..(formula.first + formula.count) as usize];
            if refs.iter().any(|r| {
                r.sheet == sheet
                    && r.rows.0 <= row
                    && row <= r.rows.1
                    && u32::from(r.cols.0) <= col
                    && col <= u32::from(r.cols.1)
            }) {
                out.push(formula.at);
            }
        }
    }
}

fn ref_hits(
    sheet_names: &[&str],
    current: u32,
    formula_ref: &FormulaRef,
    precedents: &BTreeSet<(u32, u32, u32)>,
) -> bool {
    let target = if let Some(name) = &formula_ref.sheet_name {
        match sheet_names
            .iter()
            .position(|sheet| sheet.eq_ignore_ascii_case(name))
        {
            Some(index) => index as u32,
            None => return false,
        }
    } else {
        current
    };
    let r0 = formula_ref.range.start.row.min(formula_ref.range.end.row);
    let r1 = formula_ref.range.start.row.max(formula_ref.range.end.row);
    let c0 = formula_ref.range.start.col.min(formula_ref.range.end.col);
    let c1 = formula_ref.range.start.col.max(formula_ref.range.end.col);
    precedents
        .range((target, r0, 0)..=(target, r1, u32::MAX))
        .any(|(_, _, col)| *col >= c0 && *col <= c1)
}

fn blank_strings(formula: &str) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '"' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        out.push(' ');
        i += 1;
        while i < chars.len() {
            if chars[i] == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    continue;
                }
                out.push(' ');
                i += 1;
                break;
            }
            out.push(' ');
            i += 1;
        }
    }
    out
}

fn cell_ref_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:(?:'((?:[^']|'')*)'|([A-Za-z_][A-Za-z0-9_.]*))!)?(\$?[A-Za-z]{1,3}\$?[0-9]{1,7})(?::(\$?[A-Za-z]{1,3}\$?[0-9]{1,7}))?"#,
        )
        .expect("cell ref regex")
    })
}
