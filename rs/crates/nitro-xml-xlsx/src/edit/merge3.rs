// SPDX-License-Identifier: MIT
//! Three-way merge of two edited copies of one workbook (#698).
//!
//! `base` is the revision both sides started from, `mine` is this side's save and `theirs` is the
//! newer revision found in storage (a colleague in Excel, an agent, another tab). The result is
//! `theirs` with this side's changes applied on top, so every part of `theirs` that the merge does
//! not touch is written byte for byte.
//!
//! What merges:
//! - cell content (values, formulas, rich text) and cell format, as separate facets, so a value
//!   changed here and a fill changed there both survive;
//! - rows and columns inserted or deleted on either side: rows and columns are aligned by their
//!   content before cells are compared, so a row inserted in `theirs` does not shift this side's
//!   edits onto the wrong row;
//! - row heights, column widths, hidden rows and columns, and row and column formats;
//! - merged cells and data-validation rules added or removed here;
//! - defined names added, changed or removed here (built-in `_xlnm.` names stay as stored);
//! - sheets added here (cells, formats, sizes, merged cells, validation, view, tab colour), and
//!   sheet renames and deletions made here.
//!
//! A cell both sides changed differently is a conflict: [`Prefer`] picks the side that wins, and
//! the report lists every conflict with all three values so the host can show them. Changes the
//! merge does not carry (conditional formats, notes, tables and the like) are listed under
//! `unmerged`, never dropped silently.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use super::cells::{clear_contents, ensure_cell, get_cell, prune_cell, set_style_id};
use super::dv::{commit as commit_validations, without as without_validations};
use super::host::XlsxHost;
use super::shift::{delete_columns, delete_rows, insert_columns, insert_rows};
use super::structure::edit_columns;
use super::structure::{add_sheet, delete_sheet, rename_sheet, validate_sheet_name};
use super::style_patch::intern_style;
use crate::address::column_label;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, CellStyle, DataValidation, DefinedName, DumpCell,
    DumpCellValue, RowInfo,
};
use crate::styles::style_at;

/// Which side wins a cell both sides changed differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Prefer {
    /// Keep the stored revision; this side's value is reported in the conflict.
    #[default]
    Theirs,
    /// Apply this side's value over the stored one; theirs is reported in the conflict.
    Mine,
}

impl Prefer {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "theirs" => Ok(Self::Theirs),
            "mine" => Ok(Self::Mine),
            other => Err(format!(
                "prefer must be \"theirs\" or \"mine\", not {other:?}"
            )),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Theirs => "theirs",
            Self::Mine => "mine",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MergeOptions {
    pub prefer: Prefer,
}

/// Merged package bytes and what happened, as JSON (see [`merge3`]).
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub bytes: Vec<u8>,
    pub report: Value,
}

/// Conflicts listed in full before the rest are only counted.
const MAX_LISTED: usize = 500;
/// Gaps up to this many cells (rows × rows) are paired by similarity; larger ones in order.
const MAX_PAIRING_CELLS: usize = 40_000;

/// Merge `mine` and `theirs`, both edited from `base`. See the module docs.
pub fn merge3(
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    opts: &MergeOptions,
) -> Result<MergeOutcome, String> {
    let mut report = Report::new(opts.prefer);
    if mine == base || mine == theirs {
        return Ok(report.finish(theirs.to_vec(), "theirs"));
    }
    if theirs == base {
        return Ok(report.finish(mine.to_vec(), "mine"));
    }
    let b = XlsxHost::open(base)?;
    let m = XlsxHost::open(mine)?;
    let mut t = XlsxHost::open(theirs)?;
    let mut plan = Plan::default();

    let to_mine = match_sheets(&b, &m);
    let to_theirs = match_sheets(&b, &t);
    for (mi, ms) in m.sheets.iter().enumerate() {
        if !to_mine.contains(&Some(mi)) {
            if ms.is_chart_sheet() {
                report.unmerged(Some(&ms.name), "addedSheet");
            } else {
                plan.add_sheets.push(mi);
            }
        }
    }
    plan_names(
        &b,
        &m,
        &t,
        &to_mine,
        &to_theirs,
        opts.prefer,
        &mut plan,
        &mut report,
    );

    for (bi, bs) in b.sheets.iter().enumerate() {
        match (to_mine[bi], to_theirs[bi]) {
            (None, None) => {}
            (None, Some(ti)) => {
                // Deleted here. Delete there too unless they changed the sheet.
                if sheet_cells_equal(&b, bs, &t, &t.sheets[ti]) || opts.prefer == Prefer::Mine {
                    plan.delete_sheets.push(ti);
                }
                if !sheet_cells_equal(&b, bs, &t, &t.sheets[ti]) {
                    report.conflict(json!({
                        "kind": "sheetDeletedHereChangedThere",
                        "sheet": bs.name,
                        "kept": opts.prefer.label(),
                    }));
                }
            }
            (Some(mi), None) => {
                if !sheet_cells_equal(&b, bs, &m, &m.sheets[mi]) {
                    report.conflict(json!({
                        "kind": "sheetDeletedThereChangedHere",
                        "sheet": bs.name,
                        "kept": "theirs",
                    }));
                }
            }
            (Some(mi), Some(ti)) => {
                let (ms, ts) = (&m.sheets[mi], &t.sheets[ti]);
                if ms.name != bs.name {
                    if ts.name == bs.name {
                        plan.renames.push((ti, ms.name.clone()));
                    } else if ts.name != ms.name {
                        report.conflict(json!({
                            "kind": "sheetName",
                            "sheet": bs.name,
                            "base": bs.name, "mine": ms.name, "theirs": ts.name,
                            "kept": opts.prefer.label(),
                        }));
                        if opts.prefer == Prefer::Mine {
                            plan.renames.push((ti, ms.name.clone()));
                        }
                    }
                }
                for what in facet_changes(bs, ms) {
                    report.unmerged(Some(&bs.name), what);
                }
                merge_sheet(&b, bs, &m, ms, &t, ti, opts.prefer, &mut plan, &mut report);
            }
        }
    }

    apply(&mut t, &m, theirs, &plan, &mut report)?;
    let bytes = if t.is_dirty() {
        crate::write::save_xlsx(&t, theirs)?
    } else {
        theirs.to_vec()
    };
    Ok(report.finish(bytes, "merged"))
}

// ---------------------------------------------------------------- defined names

/// Built-in names (`_xlnm.Print_Area`, `_xlnm._FilterDatabase`) belong to the page setup and the
/// filter they describe; the merge leaves them as the stored copy has them.
fn is_builtin_name(n: &str) -> bool {
    n.len() >= 6 && n[..6].eq_ignore_ascii_case("_xlnm.")
}

fn names_by_key(
    h: &XlsxHost,
    scope_of: &dyn Fn(usize) -> Scope,
) -> BTreeMap<(String, Scope), (String, NameValue)> {
    h.workbook
        .defined_names
        .iter()
        .filter(|n| !is_builtin_name(&n.name))
        .map(|n| {
            let scope = n.local_sheet.map_or(Scope::Book, |i| scope_of(i as usize));
            (
                (n.name.to_lowercase(), scope),
                (
                    n.name.clone(),
                    (n.formula.clone(), n.hidden, n.comment.clone()),
                ),
            )
        })
        .collect()
}

/// Names added, changed or removed here, carried to `theirs` unless they changed the same name.
#[allow(clippy::too_many_arguments)]
fn plan_names(
    b: &XlsxHost,
    m: &XlsxHost,
    t: &XlsxHost,
    to_mine: &[Option<usize>],
    to_theirs: &[Option<usize>],
    prefer: Prefer,
    plan: &mut Plan,
    report: &mut Report,
) {
    let back = |map: &[Option<usize>], h: &XlsxHost, i: usize| {
        map.iter()
            .position(|x| *x == Some(i))
            .map_or_else(|| Scope::Added(h.sheets[i].name.clone()), Scope::Base)
    };
    let nb = names_by_key(b, &Scope::Base);
    let nm = names_by_key(m, &|i| back(to_mine, m, i));
    let nt = names_by_key(t, &|i| back(to_theirs, t, i));
    let mut keys: Vec<&(String, Scope)> = nb.keys().chain(nm.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        let (vb, vm, vt) = (
            nb.get(key).map(|x| &x.1),
            nm.get(key).map(|x| &x.1),
            nt.get(key).map(|x| &x.1),
        );
        if vb == vm || vt == vm {
            continue;
        }
        let shown = nm.get(key).or(nb.get(key)).map_or("", |x| x.0.as_str());
        if vt != vb {
            report.conflict(json!({
                "kind": "definedName",
                "name": shown,
                "kept": prefer.label(),
            }));
            if prefer == Prefer::Theirs {
                continue;
            }
        }
        let scope = match &key.1 {
            Scope::Book => NameTarget::Book,
            Scope::Base(bi) => match to_theirs[*bi] {
                Some(ti) => NameTarget::SheetId(t.sheets[ti].sheet_id),
                None => {
                    report.unmerged(Some(&b.sheets[*bi].name), "definedNames");
                    continue;
                }
            },
            Scope::Added(name) => NameTarget::Added(name.clone()),
        };
        plan.names.push(NameSet {
            name: shown.to_owned(),
            scope,
            value: vm.cloned(),
        });
    }
}

fn set_name(t: &mut XlsxHost, n: &NameSet, added: &HashMap<String, u32>, report: &mut Report) {
    let id = match &n.scope {
        NameTarget::Book => None,
        NameTarget::SheetId(id) => Some(*id),
        NameTarget::Added(name) => match added.get(name) {
            Some(id) => Some(*id),
            None => {
                report.unmerged(Some(name), "definedNames");
                return;
            }
        },
    };
    let local = match id {
        None => None,
        Some(id) => match t.sheets.iter().position(|s| s.sheet_id == id) {
            Some(i) => Some(i as u32),
            None => {
                report.unmerged(None, "definedNames");
                return;
            }
        },
    };
    let names = &mut t.workbook.defined_names;
    let at = names
        .iter()
        .position(|d| d.local_sheet == local && d.name.eq_ignore_ascii_case(&n.name));
    match (&n.value, at) {
        (None, Some(i)) => {
            names.remove(i);
        }
        (None, None) => return,
        (Some((formula, hidden, comment)), Some(i)) => {
            let d = &mut names[i];
            d.formula = formula.clone();
            d.hidden = *hidden;
            d.comment = comment.clone();
        }
        (Some((formula, hidden, comment)), None) => names.push(DefinedName {
            name: n.name.clone(),
            formula: formula.clone(),
            local_sheet: local,
            hidden: *hidden,
            comment: comment.clone(),
        }),
    }
    t.workbook_dirty = true;
    report.names += 1;
}

// ---------------------------------------------------------------- report

struct Report {
    prefer: Prefer,
    conflicts: Vec<Value>,
    conflict_count: usize,
    unmerged: Vec<Value>,
    warnings: Vec<String>,
    cells: usize,
    formats: usize,
    line_formats: usize,
    merges: usize,
    validations: usize,
    names: usize,
    sheets_added: usize,
    rows_inserted: u32,
    rows_deleted: u32,
    cols_inserted: u32,
    cols_deleted: u32,
}

impl Report {
    fn new(prefer: Prefer) -> Self {
        Self {
            prefer,
            conflicts: Vec::new(),
            conflict_count: 0,
            unmerged: Vec::new(),
            warnings: Vec::new(),
            cells: 0,
            formats: 0,
            rows_inserted: 0,
            line_formats: 0,
            merges: 0,
            validations: 0,
            names: 0,
            sheets_added: 0,
            rows_deleted: 0,
            cols_inserted: 0,
            cols_deleted: 0,
        }
    }

    fn conflict(&mut self, c: Value) {
        self.conflict_count += 1;
        if self.conflicts.len() < MAX_LISTED {
            self.conflicts.push(c);
        }
    }

    fn unmerged(&mut self, sheet: Option<&str>, what: &str) {
        let entry = json!({ "sheet": sheet, "what": what });
        if !self.unmerged.contains(&entry) {
            self.unmerged.push(entry);
        }
    }

    fn warn(&mut self, w: String) {
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    fn finish(self, bytes: Vec<u8>, result: &str) -> MergeOutcome {
        let report = json!({
            "result": result,
            "prefer": self.prefer.label(),
            "applied": {
                "cells": self.cells,
                "formats": self.formats,
                "rowsInserted": self.rows_inserted,
                "lineFormats": self.line_formats,
                "mergedCells": self.merges,
                "dataValidations": self.validations,
                "definedNames": self.names,
                "sheetsAdded": self.sheets_added,
                "rowsDeleted": self.rows_deleted,
                "columnsInserted": self.cols_inserted,
                "columnsDeleted": self.cols_deleted,
            },
            "conflictCount": self.conflict_count,
            "conflicts": self.conflicts,
            "unmerged": self.unmerged,
            "warnings": self.warnings,
        });
        MergeOutcome { bytes, report }
    }
}

// ---------------------------------------------------------------- sheets

/// Base sheet index → other sheet index: by `sheetId`, then by name.
fn match_sheets(base: &XlsxHost, other: &XlsxHost) -> Vec<Option<usize>> {
    let mut used = vec![false; other.sheets.len()];
    let mut out = vec![None; base.sheets.len()];
    for (bi, bs) in base.sheets.iter().enumerate() {
        if let Some(oi) = other
            .sheets
            .iter()
            .position(|os| os.sheet_id == bs.sheet_id && os.sheet_id != 0)
        {
            if !used[oi] {
                used[oi] = true;
                out[bi] = Some(oi);
            }
        }
    }
    for (bi, bs) in base.sheets.iter().enumerate() {
        if out[bi].is_some() {
            continue;
        }
        if let Some(oi) =
            (0..other.sheets.len()).find(|&oi| !used[oi] && other.sheets[oi].name == bs.name)
        {
            used[oi] = true;
            out[bi] = Some(oi);
        }
    }
    out
}

/// Sheet-level properties the merge does not carry, by name, that differ between base and mine.
fn facet_changes(b: &ActiveWorksheet, m: &ActiveWorksheet) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut check = |what: &'static str, x: String, y: String| {
        if x != y {
            out.push(what);
        }
    };
    check(
        "conditionalFormats",
        format!("{:?}", b.conditional_formats),
        format!("{:?}", m.conditional_formats),
    );
    check("notes", format!("{:?}", b.notes), format!("{:?}", m.notes));
    check(
        "hyperlinks",
        format!("{:?}", b.hyperlinks),
        format!("{:?}", m.hyperlinks),
    );
    check(
        "drawings",
        format!("{:?}", b.drawings),
        format!("{:?}", m.drawings),
    );
    check(
        "tables",
        format!("{:?}", b.tables),
        format!("{:?}", m.tables),
    );
    check(
        "autoFilter",
        format!("{:?}", b.auto_filter),
        format!("{:?}", m.auto_filter),
    );
    check(
        "pageLayout",
        format!("{:?}", b.page_layout),
        format!("{:?}", m.page_layout),
    );
    out
}

fn sheet_cells_equal(
    hx: &XlsxHost,
    x: &ActiveWorksheet,
    hy: &XlsxHost,
    y: &ActiveWorksheet,
) -> bool {
    let key = |h: &XlsxHost, s: &ActiveWorksheet| {
        let mut v: Vec<(u32, u32, Content, String)> = s
            .cells
            .iter()
            .map(|c| {
                (
                    c.row,
                    c.col,
                    content(Some(c)),
                    format!("{:?}", style_of(h, s, c.row, c.col)),
                )
            })
            .filter(|(_, _, c, _)| *c != Content::Empty)
            .collect();
        v.sort_by_key(|(r, c, _, _)| (*r, *c));
        v
    };
    key(hx, x) == key(hy, y)
}

// ---------------------------------------------------------------- cells

/// What a cell holds, compared across workbooks (formula text, not its cached value).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Content {
    Empty,
    Number(u64),
    Text(String),
    Rich(String, String),
    Bool(bool),
    Error(String),
    Formula(String),
}

impl Hash for Content {
    fn hash<H: Hasher>(&self, h: &mut H) {
        match self {
            Content::Empty => 0u8.hash(h),
            Content::Number(n) => (1u8, n).hash(h),
            Content::Text(s) => (2u8, s).hash(h),
            Content::Rich(s, r) => (3u8, s, r).hash(h),
            Content::Bool(b) => (4u8, b).hash(h),
            Content::Error(e) => (5u8, e).hash(h),
            Content::Formula(f) => (6u8, f).hash(h),
        }
    }
}

fn number_bits(n: f64) -> u64 {
    if n == 0.0 {
        0
    } else {
        n.to_bits()
    }
}

fn content(cell: Option<&DumpCell>) -> Content {
    let Some(c) = cell else {
        return Content::Empty;
    };
    if let Some(f) = &c.formula {
        return Content::Formula(f.trim_start_matches('=').to_owned());
    }
    match &c.value {
        DumpCellValue::Null => Content::Empty,
        DumpCellValue::Number(n) => Content::Number(number_bits(*n)),
        DumpCellValue::NumberRaw(s) => match s.parse::<f64>() {
            Ok(n) => Content::Number(number_bits(n)),
            Err(_) => Content::Text(s.to_string()),
        },
        DumpCellValue::String(s) => match c.rich_text() {
            Some(runs) => Content::Rich(s.to_string(), format!("{runs:?}")),
            None => Content::Text(s.to_string()),
        },
        DumpCellValue::Bool(b) => Content::Bool(*b),
        DumpCellValue::Error(e) => Content::Error(e.to_string()),
    }
}

fn content_json(c: &Content) -> Value {
    match c {
        Content::Empty => Value::Null,
        Content::Number(bits) => json!(f64::from_bits(*bits)),
        Content::Text(s) | Content::Rich(s, _) => json!(s),
        Content::Bool(b) => json!(b),
        Content::Error(e) => json!(e),
        Content::Formula(f) => json!(format!("={f}")),
    }
}

fn style_of<'a>(h: &'a XlsxHost, s: &ActiveWorksheet, row: u32, col: u32) -> &'a CellStyle {
    style_at(&h.workbook.styles, super::cells::cell_style_id(s, row, col))
}

fn hash_of<T: Hash>(t: T) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

// ---------------------------------------------------------------- alignment

/// Old index → new index for one axis. `None`: deleted on that side.
#[derive(Debug, Clone)]
struct AxisMap {
    fwd: Vec<Option<u32>>,
    /// New index → old index (`None`: inserted on that side).
    back: Vec<Option<u32>>,
    /// Past both extents, new = old + `tail`.
    tail: i64,
}

impl AxisMap {
    fn get(&self, i: u32) -> Option<u32> {
        match self.fwd.get(i as usize) {
            Some(v) => *v,
            // Past the compared extent both sides are empty and line up.
            None => u32::try_from(i as i64 + self.tail).ok(),
        }
    }
    fn back(&self, j: u32) -> Option<u32> {
        match self.back.get(j as usize) {
            Some(v) => *v,
            None => u32::try_from(j as i64 - self.tail).ok(),
        }
    }
    fn identity(&self) -> bool {
        self.tail == 0
            && self
                .fwd
                .iter()
                .enumerate()
                .all(|(i, v)| *v == Some(i as u32))
            && self
                .back
                .iter()
                .enumerate()
                .all(|(j, v)| *v == Some(j as u32))
    }
}

/// Align two signature sequences: equal runs by patience anchors, then each gap paired by
/// similarity (or in order when both sides of the gap have the same length).
fn align(a: &[u64], b: &[u64], sim: &dyn Fn(usize, usize) -> u32) -> AxisMap {
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    patience(a, b, 0, a.len(), 0, b.len(), &mut pairs, sim);
    pairs.sort_unstable();
    let mut fwd = vec![None; a.len()];
    let mut back = vec![None; b.len()];
    let (mut il, mut jl) = (-1i64, -1i64);
    for (i, j) in pairs {
        fwd[i] = Some(j as u32);
        back[j] = Some(i as u32);
        (il, jl) = (il.max(i as i64), jl.max(j as i64));
    }
    // After the last pair, unpaired lines on both sides pair in order, and lines left over on the
    // new side are where the old side simply had nothing yet (a value typed past the last used
    // row or column), not an insertion that would push the other side's lines along.
    let (ra, rb) = (a.len() as i64 - il - 1, b.len() as i64 - jl - 1);
    let common = ra.min(rb);
    for k in 0..common {
        let (i, j) = ((il + 1 + k) as usize, (jl + 1 + k) as usize);
        fwd[i] = Some(j as u32);
        back[j] = Some(i as u32);
    }
    let tail = jl + 1 + common - a.len() as i64;
    for (j, slot) in back.iter_mut().enumerate().skip((jl + 1 + common) as usize) {
        *slot = u32::try_from(j as i64 - tail).ok();
    }
    AxisMap { fwd, back, tail }
}

#[allow(clippy::too_many_arguments)]
fn patience(
    a: &[u64],
    b: &[u64],
    mut alo: usize,
    mut ahi: usize,
    mut blo: usize,
    mut bhi: usize,
    out: &mut Vec<(usize, usize)>,
    sim: &dyn Fn(usize, usize) -> u32,
) {
    while alo < ahi && blo < bhi && a[alo] == b[blo] {
        out.push((alo, blo));
        alo += 1;
        blo += 1;
    }
    while alo < ahi && blo < bhi && a[ahi - 1] == b[bhi - 1] {
        out.push((ahi - 1, bhi - 1));
        ahi -= 1;
        bhi -= 1;
    }
    if alo == ahi || blo == bhi {
        return;
    }
    // Signatures unique on both sides, in `a` order.
    let mut seen: HashMap<u64, (u32, usize, u32, usize)> = HashMap::new();
    for (i, s) in a.iter().enumerate().take(ahi).skip(alo) {
        let e = seen.entry(*s).or_insert((0, i, 0, 0));
        e.0 += 1;
    }
    for (j, s) in b.iter().enumerate().take(bhi).skip(blo) {
        if let Some(e) = seen.get_mut(s) {
            e.2 += 1;
            e.3 = j;
        }
    }
    let mut uniq: Vec<(usize, usize)> = seen
        .values()
        .filter(|e| e.0 == 1 && e.2 == 1)
        .map(|e| (e.1, e.3))
        .collect();
    uniq.sort_unstable();
    let anchors = longest_increasing(&uniq);
    if anchors.is_empty() {
        pair_gap(alo, ahi, blo, bhi, out, sim);
        return;
    }
    let (mut pa, mut pb) = (alo, blo);
    for (i, j) in anchors {
        patience(a, b, pa, i, pb, j, out, sim);
        out.push((i, j));
        pa = i + 1;
        pb = j + 1;
    }
    patience(a, b, pa, ahi, pb, bhi, out, sim);
}

/// Longest run of pairs increasing in both coordinates (input sorted by the first).
fn longest_increasing(v: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![usize::MAX; v.len()];
    for (k, &(_, j)) in v.iter().enumerate() {
        let pos = tails.partition_point(|&t| v[t].1 < j);
        if pos > 0 {
            prev[k] = tails[pos - 1];
        }
        if pos == tails.len() {
            tails.push(k);
        } else {
            tails[pos] = k;
        }
    }
    let mut out = Vec::new();
    let mut k = tails.last().copied().unwrap_or(usize::MAX);
    while k != usize::MAX {
        out.push(v[k]);
        k = prev[k];
    }
    out.reverse();
    out
}

/// Pair the changed lines of one gap: in order when both sides have the same count, else the
/// monotonic pairing with the most equal cells (pairs with nothing in common stay unpaired).
fn pair_gap(
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
    out: &mut Vec<(usize, usize)>,
    sim: &dyn Fn(usize, usize) -> u32,
) {
    let (la, lb) = (ahi - alo, bhi - blo);
    if la == lb || la * lb > MAX_PAIRING_CELLS {
        if la == lb {
            out.extend((0..la).map(|k| (alo + k, blo + k)));
        }
        return;
    }
    // score[i][j]: best total for a[alo+i..], b[blo+j..].
    let w = lb + 1;
    let mut score = vec![0u32; (la + 1) * w];
    for i in (0..la).rev() {
        for j in (0..lb).rev() {
            let s = sim(alo + i, blo + j);
            let take = if s > 0 {
                s + score[(i + 1) * w + j + 1]
            } else {
                0
            };
            score[i * w + j] = take.max(score[(i + 1) * w + j]).max(score[i * w + j + 1]);
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < la && j < lb {
        let s = sim(alo + i, blo + j);
        if s > 0 && score[i * w + j] == s + score[(i + 1) * w + j + 1] {
            out.push((alo + i, blo + j));
            i += 1;
            j += 1;
        } else if score[i * w + j] == score[(i + 1) * w + j] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

/// Cells of a sheet as `(row, col) → content`, non-empty only.
fn grid(s: &ActiveWorksheet) -> HashMap<(u32, u32), Content> {
    s.cells
        .iter()
        .filter_map(|c| {
            let k = content(Some(c));
            (k != Content::Empty).then_some(((c.row, c.col), k))
        })
        .collect()
}

fn extent(g: &HashMap<(u32, u32), Content>) -> (u32, u32) {
    g.keys()
        .fold((0, 0), |(r, c), &(cr, cc)| (r.max(cr + 1), c.max(cc + 1)))
}

/// Column map then row map from `base` to `other`.
fn align_sheet(
    gb: &HashMap<(u32, u32), Content>,
    go: &HashMap<(u32, u32), Content>,
) -> (AxisMap, AxisMap) {
    let (rb, cb) = extent(gb);
    let (ro, co) = extent(go);
    // 1. A first column pass on content alone (row positions ignored), so rows inserted on
    // the other side do not make every column look changed.
    let content_sigs = |g: &HashMap<(u32, u32), Content>, n: u32| {
        let mut v = vec![0u64; n as usize];
        for (&(_, c), k) in g {
            v[c as usize] = v[c as usize].wrapping_add(hash_of(k));
        }
        v
    };
    let mut by_col_b: HashMap<u32, Vec<(u32, &Content)>> = HashMap::new();
    for (&(r, c), k) in gb {
        by_col_b.entry(c).or_default().push((r, k));
    }
    let mut kinds_o: HashMap<u32, HashMap<&Content, u32>> = HashMap::new();
    for (&(_, c), k) in go {
        *kinds_o.entry(c).or_default().entry(k).or_default() += 1;
    }
    let content_sim = |i: usize, j: usize| {
        let (Some(cells), Some(other)) = (by_col_b.get(&(i as u32)), kinds_o.get(&(j as u32)))
        else {
            return 0;
        };
        cells.iter().filter(|(_, k)| other.contains_key(k)).count() as u32
    };
    let cols0 = align(&content_sigs(gb, cb), &content_sigs(go, co), &content_sim);
    // 2. Rows: signature from (base column, content), so a column inserted on the other side
    // does not make every row look changed.
    let mut sig_b = vec![0u64; rb as usize];
    for (&(r, c), k) in gb {
        sig_b[r as usize] = sig_b[r as usize].wrapping_add(hash_of((c, k)));
    }
    let mut sig_o = vec![0u64; ro as usize];
    let mut by_row_o: BTreeMap<u32, Vec<(u32, &Content)>> = BTreeMap::new();
    for (&(r, c), k) in go {
        if let Some(bc) = cols0.back(c) {
            sig_o[r as usize] = sig_o[r as usize].wrapping_add(hash_of((bc, k)));
            by_row_o.entry(r).or_default().push((bc, k));
        }
    }
    let mut by_row_b: BTreeMap<u32, Vec<(u32, &Content)>> = BTreeMap::new();
    for (&(r, c), k) in gb {
        by_row_b.entry(r).or_default().push((c, k));
    }
    let row_sim = |i: usize, j: usize| {
        let (Some(x), Some(y)) = (by_row_b.get(&(i as u32)), by_row_o.get(&(j as u32))) else {
            return 0;
        };
        x.iter().filter(|e| y.contains(e)).count() as u32
    };
    let rows = align(&sig_b, &sig_o, &row_sim);
    // 3. Columns again, now from (base row, content) with the rows aligned, which tells apart
    // columns that hold the same values in a different order.
    let mut csig_b = vec![0u64; cb as usize];
    for (&(r, c), k) in gb {
        csig_b[c as usize] = csig_b[c as usize].wrapping_add(hash_of((r, k)));
    }
    let mut csig_o = vec![0u64; co as usize];
    let mut go_by_base_row: HashMap<(u32, u32), &Content> = HashMap::new();
    for (&(r, c), k) in go {
        if let Some(br) = rows.back(r) {
            csig_o[c as usize] = csig_o[c as usize].wrapping_add(hash_of((br, k)));
            go_by_base_row.insert((br, c), k);
        }
    }
    let col_sim = |i: usize, j: usize| {
        by_col_b.get(&(i as u32)).map_or(0, |cells| {
            cells
                .iter()
                .filter(|(r, k)| go_by_base_row.get(&(*r, j as u32)) == Some(k))
                .count() as u32
        })
    };
    let cols = align(&csig_b, &csig_o, &col_sim);
    (cols, rows)
}

// ---------------------------------------------------------------- plan

/// A cell to write in `theirs`. Coordinates are `theirs` coordinates before any structural op,
/// or, for `inserted`, final coordinates on the `theirs` side of the inserted run (see [`apply`]).
#[derive(Debug, Clone)]
struct Write {
    sheet: usize,
    row: Pos,
    col: Pos,
    /// `Some(cell)`: this content (`None` inside: clear it).
    content: Option<Option<DumpCell>>,
    style: Option<CellStyle>,
}

/// A row or column in `theirs`: an existing one, or the `k`-th of a run inserted before `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    At(u32),
    New { at: u32, k: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shift {
    Insert { at: u32, n: u32 },
    Delete { at: u32, n: u32 },
}

#[derive(Default)]
struct Plan {
    writes: Vec<Write>,
    /// Per theirs sheet: row shifts and column shifts.
    rows: BTreeMap<usize, Vec<Shift>>,
    cols: BTreeMap<usize, Vec<Shift>>,
    renames: Vec<(usize, String)>,
    delete_sheets: Vec<usize>,
    lines: Vec<LineSet>,
    merges: Vec<MergeSet>,
    /// Validation rules to take out of `theirs` before anything moves, as `theirs` has them.
    dv_remove: Vec<(usize, DataValidation)>,
    /// Validation rules from here, with their ranges' corners in `theirs` (see [`Pos`]).
    dv_add: Vec<DvAdd>,
    /// Mine sheet indexes of sheets added here.
    add_sheets: Vec<usize>,
    names: Vec<NameSet>,
}

#[derive(Debug, Clone)]
struct DvAdd {
    sheet: usize,
    rule: DataValidation,
    ranges: Vec<((Pos, Pos), (Pos, Pos))>,
}

/// Which sheet a defined name belongs to, comparable across the three copies.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Book,
    /// A sheet that exists in base, by base index.
    Base(usize),
    /// A sheet added on one side, by its name there.
    Added(String),
}

/// What a defined name says: formula, hidden, comment.
type NameValue = (String, Option<bool>, Option<String>);

/// Set (`Some`) or remove (`None`) a defined name in `theirs`.
#[derive(Debug, Clone)]
struct NameSet {
    name: String,
    /// The `sheetId` in `theirs` of a sheet-scoped name, or the added sheet's name here.
    scope: NameTarget,
    value: Option<NameValue>,
}

#[derive(Debug, Clone)]
enum NameTarget {
    Book,
    SheetId(u32),
    Added(String),
}

/// Height or width, hidden flag and format of one row or column, with the format resolved so
/// two workbooks' style tables compare.
#[derive(Debug, Clone, PartialEq, Default)]
struct LineMeta {
    size: Option<f64>,
    custom: Option<bool>,
    hidden: Option<bool>,
    style: Option<CellStyle>,
    outline: Option<f64>,
    collapsed: Option<bool>,
}

#[derive(Debug, Clone)]
struct LineSet {
    sheet: usize,
    is_row: bool,
    pos: Pos,
    meta: LineMeta,
}

/// Add (or remove) the merged range with these corners in `theirs`.
#[derive(Debug, Clone)]
struct MergeSet {
    sheet: usize,
    add: bool,
    rows: (Pos, Pos),
    cols: (Pos, Pos),
}

fn row_meta(h: &XlsxHost, s: &ActiveWorksheet, r: u32) -> LineMeta {
    let Some(i) = s.row_info.get(&r) else {
        return LineMeta::default();
    };
    LineMeta {
        size: i.height,
        custom: i.custom_height,
        hidden: i.hidden,
        style: i
            .style_id
            .map(|id| style_at(&h.workbook.styles, Some(id)).clone()),
        outline: i.outline_level,
        collapsed: i.collapsed,
    }
}

fn col_meta(h: &XlsxHost, s: &ActiveWorksheet, c: u32) -> LineMeta {
    let Some(i) = s.columns.iter().find(|i| i.min <= c && c <= i.max) else {
        return LineMeta::default();
    };
    LineMeta {
        size: i.width,
        custom: i.custom_width,
        hidden: i.hidden,
        style: i
            .style_id
            .map(|id| style_at(&h.workbook.styles, Some(id)).clone()),
        outline: i.outline_level,
        collapsed: i.collapsed,
    }
}

/// Rows or columns of `s` that carry any height, width, hidden flag or format.
fn lines_with_meta(s: &ActiveWorksheet, is_row: bool) -> Vec<u32> {
    if is_row {
        s.row_info.keys().copied().collect()
    } else {
        s.columns.iter().flat_map(|i| i.min..=i.max).collect()
    }
}

fn range_key(r: &CellRange) -> (u32, u32, u32, u32) {
    (r.start.row, r.start.col, r.end.row, r.end.col)
}

fn ranges_overlap(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

/// Runs of consecutive indexes.
fn runs(mut v: Vec<u32>) -> Vec<(u32, u32)> {
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for x in v {
        match out.last_mut() {
            Some((s, n)) if *s + *n == x => *n += 1,
            _ => out.push((x, 1)),
        }
    }
    out
}

/// Where a line inserted on mine at `mine_index` lands in theirs: after the theirs image of the
/// nearest earlier mine line that exists in base and in theirs.
fn insert_anchor(mine_index: u32, mm: &AxisMap, mt: &AxisMap) -> u32 {
    let mut j = mine_index;
    while j > 0 {
        j -= 1;
        if let Some(bi) = mm.back(j) {
            let mut bi = bi as i64;
            while bi >= 0 {
                if let Some(ti) = mt.get(bi as u32) {
                    return ti + 1;
                }
                bi -= 1;
            }
            return 0;
        }
    }
    0
}

#[allow(clippy::too_many_arguments)]
fn merge_sheet(
    hb: &XlsxHost,
    bs: &ActiveWorksheet,
    hm: &XlsxHost,
    ms: &ActiveWorksheet,
    ht: &XlsxHost,
    ti: usize,
    prefer: Prefer,
    plan: &mut Plan,
    report: &mut Report,
) {
    let ts = &ht.sheets[ti];
    let (gb, gm, gt) = (grid(bs), grid(ms), grid(ts));
    let (cm, rm) = align_sheet(&gb, &gm);
    let (ct, rt) = align_sheet(&gb, &gt);
    let theirs_shifted = !ct.identity() || !rt.identity();
    let name = &bs.name;
    fn cell_at(s: &ActiveWorksheet, r: u32, c: u32) -> Option<&DumpCell> {
        get_cell(s, r, c)
    }
    let addr = |r: u32, c: u32| format!("{}{}", column_label(c), r + 1);

    // Positions to compare, in base coordinates: every base cell plus every mine cell that maps
    // back to base, plus styled cells (a format change on an empty cell).
    let mut positions: Vec<(u32, u32)> = bs.cells.iter().map(|c| (c.row, c.col)).collect();
    for c in &ms.cells {
        if let (Some(r), Some(col)) = (rm.back(c.row), cm.back(c.col)) {
            positions.push((r, col));
        }
    }
    positions.sort_unstable();
    positions.dedup();

    let mut wrote_formula = false;
    for (br, bc) in positions {
        let (Some(mr), Some(mc)) = (rm.get(br), cm.get(bc)) else {
            continue; // the row or column was deleted here: handled below
        };
        let (bcell, mcell) = (cell_at(bs, br, bc), cell_at(ms, mr, mc));
        let (kb, km) = (content(bcell), content(mcell));
        let (sb, sm) = (style_of(hb, bs, br, bc), style_of(hm, ms, mr, mc));
        let content_changed = kb != km;
        let style_changed = sb != sm;
        if !content_changed && !style_changed {
            continue;
        }
        let (Some(tr), Some(tc)) = (rt.get(br), ct.get(bc)) else {
            report.conflict(json!({
                "kind": "changedHereDeletedThere",
                "sheet": name, "cell": addr(br, bc), "mine": content_json(&km), "kept": "theirs",
            }));
            continue;
        };
        let tcell = cell_at(ts, tr, tc);
        let kt = content(tcell);
        let st = style_of(ht, ts, tr, tc);
        let mut w = Write {
            sheet: ti,
            row: Pos::At(tr),
            col: Pos::At(tc),
            content: None,
            style: None,
        };
        if content_changed && kt != km {
            if kt == kb || prefer == Prefer::Mine {
                w.content = Some(mcell.cloned());
                wrote_formula |= matches!(km, Content::Formula(_));
            }
            if kt != kb {
                report.conflict(json!({
                    "kind": "cell",
                    "sheet": ts.name, "cell": addr(tr, tc),
                    "base": content_json(&kb), "mine": content_json(&km), "theirs": content_json(&kt),
                    "kept": prefer.label(),
                }));
            }
        }
        if style_changed && st != sm {
            if st == sb || prefer == Prefer::Mine {
                w.style = Some(sm.clone());
            }
            if st != sb {
                report.conflict(json!({
                    "kind": "format",
                    "sheet": ts.name, "cell": addr(tr, tc),
                    "kept": prefer.label(),
                }));
            }
        }
        if w.content.is_some() || w.style.is_some() {
            plan.writes.push(w);
        }
    }

    // Lines deleted here: delete them there unless they were changed there.
    let index = |s: &ActiveWorksheet, by_row: bool| {
        let mut m: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, c) in s.cells.iter().enumerate() {
            m.entry(if by_row { c.row } else { c.col })
                .or_default()
                .push(i);
        }
        m
    };
    let (b_rows, b_cols, t_rows, t_cols) = (
        index(bs, true),
        index(bs, false),
        index(ts, true),
        index(ts, false),
    );
    let line_unchanged = |is_row: bool, bi: u32, ti_: u32| -> bool {
        let (bl, tl) = if is_row {
            (&b_rows, &t_rows)
        } else {
            (&b_cols, &t_cols)
        };
        let none = Vec::new();
        bl.get(&bi)
            .unwrap_or(&none)
            .iter()
            .map(|&i| &bs.cells[i])
            .all(|c| {
                let (r, col) = if is_row {
                    (Some(ti_), ct.get(c.col))
                } else {
                    (rt.get(c.row), Some(ti_))
                };
                match (r, col) {
                    (Some(r), Some(col)) => content(Some(c)) == content(cell_at(ts, r, col)),
                    _ => true,
                }
            })
            && tl
                .get(&ti_)
                .unwrap_or(&none)
                .iter()
                .map(|&i| &ts.cells[i])
                .all(|c| {
                    let back = if is_row {
                        (Some(bi), ct.back(c.col))
                    } else {
                        (rt.back(c.row), Some(bi))
                    };
                    match back {
                        (Some(r), Some(col)) => content(cell_at(bs, r, col)) == content(Some(c)),
                        _ => content(Some(c)) == Content::Empty,
                    }
                })
    };
    for (is_row, mine_map, theirs_map) in [(true, &rm, &rt), (false, &cm, &ct)] {
        let mut gone = Vec::new();
        for (bi, v) in mine_map.fwd.iter().enumerate() {
            if v.is_some() {
                continue;
            }
            let Some(ti_) = theirs_map.get(bi as u32) else {
                continue; // deleted on both sides
            };
            if line_unchanged(is_row, bi as u32, ti_) || prefer == Prefer::Mine {
                gone.push(ti_);
            }
            if !line_unchanged(is_row, bi as u32, ti_) {
                report.conflict(json!({
                    "kind": if is_row { "rowDeletedHereChangedThere" } else { "columnDeletedHereChangedThere" },
                    "sheet": ts.name,
                    "index": ti_ + 1,
                    "kept": prefer.label(),
                }));
            }
        }
        let target = if is_row {
            &mut plan.rows
        } else {
            &mut plan.cols
        };
        for (at, n) in runs(gone) {
            target.entry(ti).or_default().push(Shift::Delete { at, n });
        }
    }

    // Lines inserted here: insert them there, then write their cells.
    let mut new_rows: BTreeMap<u32, (u32, u32)> = BTreeMap::new(); // mine row → (at, k)
    let mut new_cols: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for (is_row, mine_map, theirs_map) in [(true, &rm, &rt), (false, &cm, &ct)] {
        let inserted: Vec<u32> = (0..mine_map.back.len() as u32)
            .filter(|&j| mine_map.back[j as usize].is_none())
            .collect();
        for (start, n) in runs(inserted) {
            let at = insert_anchor(start, mine_map, theirs_map);
            let target = if is_row {
                &mut plan.rows
            } else {
                &mut plan.cols
            };
            target.entry(ti).or_default().push(Shift::Insert { at, n });
            let into = if is_row { &mut new_rows } else { &mut new_cols };
            for k in 0..n {
                into.insert(start + k, (at, k));
            }
        }
    }
    for c in &ms.cells {
        let row_new = new_rows.get(&c.row);
        let col_new = new_cols.get(&c.col);
        if row_new.is_none() && col_new.is_none() {
            continue;
        }
        let row = match row_new {
            Some(&(at, k)) => Pos::New { at, k },
            None => match rm.back(c.row).and_then(|b| rt.get(b)) {
                Some(r) => Pos::At(r),
                None => continue,
            },
        };
        let col = match col_new {
            Some(&(at, k)) => Pos::New { at, k },
            None => match cm.back(c.col).and_then(|b| ct.get(b)) {
                Some(x) => Pos::At(x),
                None => continue,
            },
        };
        let style = style_of(hm, ms, c.row, c.col);
        let default_style = style_at(&hm.workbook.styles, None);
        wrote_formula |= c.formula.is_some();
        plan.writes.push(Write {
            sheet: ti,
            row,
            col,
            content: (content(Some(c)) != Content::Empty).then(|| Some(c.clone())),
            style: (style != default_style).then(|| style.clone()),
        });
    }
    merge_lines_and_merges(
        (hb, bs),
        (hm, ms),
        (ht, ts),
        ti,
        (&rm, &cm, &rt, &ct),
        (&new_rows, &new_cols),
        prefer,
        plan,
        report,
    );
    if wrote_formula && theirs_shifted {
        report.warn(format!(
            "{name}: rows or columns moved in the stored copy; formulas carried from this copy keep their references as typed"
        ));
    }
}

type Side<'a> = (&'a XlsxHost, &'a ActiveWorksheet);
/// Mine line inserted here → (`at`, `k`) of its [`Pos::New`] in theirs.
type NewLines = BTreeMap<u32, (u32, u32)>;

/// Row and column formats and merged cells changed here, carried to `theirs` (see [`Plan`]).
#[allow(clippy::too_many_arguments)]
fn merge_lines_and_merges(
    (hb, bs): Side,
    (hm, ms): Side,
    (ht, ts): Side,
    ti: usize,
    (rm, cm, rt, ct): (&AxisMap, &AxisMap, &AxisMap, &AxisMap),
    (new_rows, new_cols): (&NewLines, &NewLines),
    prefer: Prefer,
    plan: &mut Plan,
    report: &mut Report,
) {
    for is_row in [true, false] {
        let (mm, tm, news) = if is_row {
            (rm, rt, new_rows)
        } else {
            (cm, ct, new_cols)
        };
        let meta = |h: &XlsxHost, s: &ActiveWorksheet, i: u32| {
            if is_row {
                row_meta(h, s, i)
            } else {
                col_meta(h, s, i)
            }
        };
        let mut idx = lines_with_meta(bs, is_row);
        idx.extend(
            lines_with_meta(ms, is_row)
                .into_iter()
                .filter_map(|j| mm.back(j)),
        );
        idx.sort_unstable();
        idx.dedup();
        for bi in idx {
            let Some(mi) = mm.get(bi) else { continue };
            let (mb, mine) = (meta(hb, bs, bi), meta(hm, ms, mi));
            if mb == mine {
                continue;
            }
            let Some(tj) = tm.get(bi) else { continue };
            let mt = meta(ht, ts, tj);
            if mt == mine {
                continue;
            }
            if mt == mb || prefer == Prefer::Mine {
                plan.lines.push(LineSet {
                    sheet: ti,
                    is_row,
                    pos: Pos::At(tj),
                    meta: mine.clone(),
                });
            }
            if mt != mb {
                report.conflict(json!({
                    "kind": if is_row { "rowFormat" } else { "columnFormat" },
                    "sheet": ts.name,
                    "index": tj + 1,
                    "kept": prefer.label(),
                }));
            }
        }
        for (&j, &(at, k)) in news {
            let m = meta(hm, ms, j);
            if m != LineMeta::default() {
                plan.lines.push(LineSet {
                    sheet: ti,
                    is_row,
                    pos: Pos::New { at, k },
                    meta: m,
                });
            }
        }
    }

    // Merged cells. A mine line maps to theirs as an existing line or one inserted here.
    let to_theirs = |is_row: bool, j: u32| -> Option<Pos> {
        let (mm, tm, news) = if is_row {
            (rm, rt, new_rows)
        } else {
            (cm, ct, new_cols)
        };
        if let Some(&(at, k)) = news.get(&j) {
            return Some(Pos::New { at, k });
        }
        mm.back(j).and_then(|b| tm.get(b)).map(Pos::At)
    };
    let base_keys: Vec<_> = bs.merges.iter().map(range_key).collect();
    let mine_in_base: Vec<Option<(u32, u32, u32, u32)>> = ms
        .merges
        .iter()
        .map(|r| {
            Some((
                rm.back(r.start.row)?,
                cm.back(r.start.col)?,
                rm.back(r.end.row)?,
                cm.back(r.end.col)?,
            ))
        })
        .collect();
    let base_in_theirs = |k: (u32, u32, u32, u32)| -> Option<CellRange> {
        Some(CellRange {
            start: CellAddress {
                row: rt.get(k.0)?,
                col: ct.get(k.1)?,
            },
            end: CellAddress {
                row: rt.get(k.2)?,
                col: ct.get(k.3)?,
            },
        })
    };
    let theirs_from_base: Vec<_> = base_keys
        .iter()
        .filter_map(|&k| base_in_theirs(k))
        .map(|r| range_key(&r))
        .collect();
    for (r, in_base) in ms.merges.iter().zip(&mine_in_base) {
        if in_base.is_some_and(|k| base_keys.contains(&k)) {
            continue; // unchanged here
        }
        let corners = (
            to_theirs(true, r.start.row),
            to_theirs(false, r.start.col),
            to_theirs(true, r.end.row),
            to_theirs(false, r.end.col),
        );
        let (Some(r0), Some(c0), Some(r1), Some(c1)) = corners else {
            report.unmerged(Some(&ts.name), "mergedCells");
            continue;
        };
        // Clashes only with a merge they added or changed over existing lines.
        let at = |p: Pos| match p {
            Pos::At(x) => Some(x),
            Pos::New { .. } => None,
        };
        let clash = match (at(r0), at(c0), at(r1), at(c1)) {
            (Some(a), Some(b), Some(c), Some(d)) => {
                let want = CellRange {
                    start: CellAddress { row: a, col: b },
                    end: CellAddress { row: c, col: d },
                };
                if ts.merges.iter().any(|m| range_key(m) == range_key(&want)) {
                    continue; // they made the same merge
                }
                ts.merges
                    .iter()
                    .any(|m| ranges_overlap(m, &want) && !theirs_from_base.contains(&range_key(m)))
            }
            _ => false,
        };
        if clash {
            report.conflict(json!({
                "kind": "mergedCells",
                "sheet": ts.name,
                "cell": format!("{}{}", column_label(r.start.col), r.start.row + 1),
                "kept": prefer.label(),
            }));
            if prefer != Prefer::Mine {
                continue;
            }
        }
        plan.merges.push(MergeSet {
            sheet: ti,
            add: true,
            rows: (r0, r1),
            cols: (c0, c1),
        });
    }
    let mine_keys: Vec<_> = mine_in_base.iter().flatten().copied().collect();
    for &k in &base_keys {
        if mine_keys.contains(&k) || rm.get(k.0).is_none() || cm.get(k.1).is_none() {
            continue; // kept here, or its lines were deleted here
        }
        let Some(img) = base_in_theirs(k) else {
            continue;
        };
        if ts.merges.iter().any(|m| range_key(m) == range_key(&img)) {
            plan.merges.push(MergeSet {
                sheet: ti,
                add: false,
                rows: (Pos::At(img.start.row), Pos::At(img.end.row)),
                cols: (Pos::At(img.start.col), Pos::At(img.end.col)),
            });
        }
    }

    // Data validation, rule by rule. A rule edited here is the old rule removed and the new one added.
    let via = |r: &CellRange, rows: &AxisMap, cols: &AxisMap, back: bool| -> Option<CellRange> {
        let fr = |x: u32| if back { rows.back(x) } else { rows.get(x) };
        let fc = |x: u32| if back { cols.back(x) } else { cols.get(x) };
        Some(CellRange {
            start: CellAddress {
                row: fr(r.start.row)?,
                col: fc(r.start.col)?,
            },
            end: CellAddress {
                row: fr(r.end.row)?,
                col: fc(r.end.col)?,
            },
        })
    };
    let in_coords = |rule: &DataValidation, rows: &AxisMap, cols: &AxisMap, back: bool| {
        let ranges: Option<Vec<CellRange>> = rule
            .ranges
            .iter()
            .map(|r| via(r, rows, cols, back))
            .collect();
        ranges.map(|ranges| DataValidation {
            ranges,
            ..rule.clone()
        })
    };
    let base_rules = &bs.data_validations;
    let mine_b: Vec<Option<DataValidation>> = ms
        .data_validations
        .iter()
        .map(|r| in_coords(r, rm, cm, true))
        .collect();
    let theirs_b: Vec<Option<DataValidation>> = ts
        .data_validations
        .iter()
        .map(|r| in_coords(r, rt, ct, true))
        .collect();
    for rule in base_rules {
        if mine_b.iter().any(|m| m.as_ref() == Some(rule)) {
            continue;
        }
        if let Some(i) = theirs_b.iter().position(|t| t.as_ref() == Some(rule)) {
            plan.dv_remove.push((ti, ts.data_validations[i].clone()));
        }
    }
    let theirs_changed: Vec<&DataValidation> = ts
        .data_validations
        .iter()
        .zip(&theirs_b)
        .filter(|(_, b)| !b.as_ref().is_some_and(|x| base_rules.contains(x)))
        .map(|(t, _)| t)
        .collect();
    for (rule, in_base) in ms.data_validations.iter().zip(&mine_b) {
        if let Some(x) = in_base {
            if base_rules.contains(x) || theirs_b.iter().any(|t| t.as_ref() == Some(x)) {
                continue; // unchanged here, or the same rule there
            }
        }
        let ranges: Option<Vec<_>> = rule
            .ranges
            .iter()
            .map(|r| {
                Some((
                    (
                        to_theirs(true, r.start.row)?,
                        to_theirs(false, r.start.col)?,
                    ),
                    (to_theirs(true, r.end.row)?, to_theirs(false, r.end.col)?),
                ))
            })
            .collect();
        let Some(ranges) = ranges else {
            report.unmerged(Some(&ts.name), "dataValidations");
            continue;
        };
        let existing = |p: Pos| match p {
            Pos::At(x) => Some(x),
            Pos::New { .. } => None,
        };
        let clash = ranges.iter().any(|&((r0, c0), (r1, c1))| {
            let (Some(a), Some(b), Some(c), Some(d)) =
                (existing(r0), existing(c0), existing(r1), existing(c1))
            else {
                return false;
            };
            let want = CellRange {
                start: CellAddress { row: a, col: b },
                end: CellAddress { row: c, col: d },
            };
            theirs_changed
                .iter()
                .any(|t| t.ranges.iter().any(|x| ranges_overlap(x, &want)))
        });
        if clash {
            let cell = rule.ranges.first().map_or(String::new(), |f| {
                format!("{}{}", column_label(f.start.col), f.start.row + 1)
            });
            report.conflict(json!({
                "kind": "dataValidation",
                "sheet": ts.name,
                "cell": cell,
                "kept": prefer.label(),
            }));
            if prefer != Prefer::Mine {
                continue;
            }
        }
        plan.dv_add.push(DvAdd {
            sheet: ti,
            rule: rule.clone(),
            ranges,
        });
    }
}

fn set_line(t: &mut XlsxHost, l: &LineSet, at: u32, report: &mut Report) {
    let style_id = l
        .meta
        .style
        .clone()
        .map(|st| intern_style(&mut t.workbook.styles, &mut t.style_cache, st));
    if style_id.is_some() {
        t.styles_dirty = true;
    }
    let si = l.sheet as u32;
    let Ok(s) = t.sheet_mut(si) else { return };
    let m = &l.meta;
    if l.is_row {
        let info = RowInfo {
            height: m.size,
            custom_height: m.custom,
            hidden: m.hidden,
            style_id,
            outline_level: m.outline,
            collapsed: m.collapsed,
        };
        if info == RowInfo::default() {
            s.row_info.remove(&at);
        } else {
            s.row_info.insert(at, info);
        }
    } else {
        edit_columns(s, &[at], |info| {
            info.width = m.size;
            info.custom_width = m.custom;
            info.hidden = m.hidden;
            info.style_id = style_id;
            info.outline_level = m.outline;
            info.collapsed = m.collapsed;
            info.best_fit = None;
        });
    }
    t.dirty_sheets.insert(si);
    report.line_formats += 1;
}

fn set_merge(t: &mut XlsxHost, m: &MergeSet, range: CellRange, report: &mut Report) {
    let si = m.sheet as u32;
    let Ok(s) = t.sheet_mut(si) else { return };
    if m.add {
        s.merges.retain(|x| !ranges_overlap(x, &range));
        s.merges.push(range);
    } else {
        s.merges.retain(|x| range_key(x) != range_key(&range));
    }
    t.dirty_sheets.insert(si);
    report.merges += 1;
}

// ---------------------------------------------------------------- apply

/// Final index of an existing line `x` after `shifts` (applied from the bottom up, deletes
/// before inserts at the same index).
fn final_existing(x: u32, shifts: &[Shift]) -> u32 {
    let mut out = x as i64;
    for s in shifts {
        match *s {
            Shift::Insert { at, n } if at <= x => out += n as i64,
            Shift::Delete { at, n } if at + n <= x => out -= n as i64,
            _ => {}
        }
    }
    out.max(0) as u32
}

fn final_inserted(at: u32, k: u32, shifts: &[Shift]) -> u32 {
    let mut out = (at + k) as i64;
    for s in shifts {
        match *s {
            Shift::Insert { at: a, n } if a < at => out += n as i64,
            Shift::Delete { at: a, n } if a + n <= at => out -= n as i64,
            _ => {}
        }
    }
    out.max(0) as u32
}

fn final_pos(p: Pos, shifts: &[Shift]) -> u32 {
    match p {
        Pos::At(x) => final_existing(x, shifts),
        Pos::New { at, k } => final_inserted(at, k, shifts),
    }
}

fn write_cell(t: &mut XlsxHost, sheet: usize, row: u32, col: u32, w: &Write, report: &mut Report) {
    let si = sheet as u32;
    let mut edited = false;
    if let Some(cell) = &w.content {
        let Ok(s) = t.sheet_mut(si) else { return };
        match cell {
            None => {
                s.ensure_cell_pos();
                if get_cell(s, row, col).is_some() {
                    clear_contents(ensure_cell(s, row, col));
                }
                prune_cell(s, row, col);
            }
            Some(src) => {
                let dst = ensure_cell(s, row, col);
                dst.value = src.value.clone();
                dst.formula = src.formula.clone();
                dst.type_tag = src.type_tag;
                dst.ext = src.ext.clone();
                if let Some(ext) = dst.ext.as_mut() {
                    // A spill anchor or array range belongs to its old position.
                    ext.spill_anchor = None;
                    ext.array_range = None;
                }
            }
        }
        report.cells += 1;
        edited = true;
    }
    if let Some(style) = &w.style {
        let id = intern_style(&mut t.workbook.styles, &mut t.style_cache, style.clone());
        t.styles_dirty = true;
        if let Ok(s) = t.sheet_mut(si) {
            let cell = ensure_cell(s, row, col);
            set_style_id(cell, id);
            prune_cell(s, row, col);
        }
        report.formats += 1;
    }
    t.mark_touched(si, row, col);
    t.dirty_sheets.insert(si);
    if edited {
        t.note_value_edit(si, row, col);
    }
}

fn apply(
    t: &mut XlsxHost,
    m: &XlsxHost,
    theirs: &[u8],
    plan: &Plan,
    report: &mut Report,
) -> Result<(), String> {
    t.set_defer_stale(true);
    let empty: Vec<Shift> = Vec::new();
    // 0. Validation rules removed here, while `theirs` still has them as they were.
    let mut by_sheet: BTreeMap<usize, Vec<&DataValidation>> = BTreeMap::new();
    for (sheet, rule) in &plan.dv_remove {
        by_sheet.entry(*sheet).or_default().push(rule);
    }
    for (sheet, gone) in by_sheet {
        let Ok(s) = t.sheet(sheet as u32) else {
            continue;
        };
        let keep: Vec<DataValidation> = s
            .data_validations
            .iter()
            .filter(|r| !gone.contains(r))
            .cloned()
            .collect();
        report.validations += gone.len();
        if commit_validations(t, sheet as u32, keep).is_err() {
            report.unmerged(None, "dataValidations");
        }
    }
    // 1. Cells that exist in theirs, before anything moves.
    for w in &plan.writes {
        if let (Pos::At(r), Pos::At(c)) = (w.row, w.col) {
            write_cell(t, w.sheet, r, c, w, report);
        }
    }
    // 2. Columns, then rows, each from the bottom up (a delete before an insert at one index).
    if !plan.rows.is_empty() || !plan.cols.is_empty() {
        t.load_carried(theirs)?;
    }
    let mut refused: Vec<usize> = Vec::new();
    for (is_row, shifts) in [(false, &plan.cols), (true, &plan.rows)] {
        for (&sheet, list) in shifts {
            let mut ordered = list.clone();
            ordered.sort_by_key(|s| match *s {
                Shift::Delete { at, .. } => (std::cmp::Reverse(at), 0),
                Shift::Insert { at, .. } => (std::cmp::Reverse(at), 1),
            });
            for s in ordered {
                let si = sheet as u32;
                let done = match (is_row, s) {
                    (true, Shift::Insert { at, n }) => insert_rows(t, si, at, n),
                    (true, Shift::Delete { at, n }) => delete_rows(t, si, at, n),
                    (false, Shift::Insert { at, n }) => insert_columns(t, si, at, n),
                    (false, Shift::Delete { at, n }) => delete_columns(t, si, at, n),
                };
                match (done, is_row, s) {
                    (Err(e), _, _) => {
                        let name = t.sheets[sheet].name.clone();
                        report
                            .unmerged(Some(&name), if is_row { "rowShift" } else { "columnShift" });
                        report.warn(format!("{name}: {e}"));
                        refused.push(sheet);
                    }
                    (Ok(()), true, Shift::Insert { n, .. }) => report.rows_inserted += n,
                    (Ok(()), true, Shift::Delete { n, .. }) => report.rows_deleted += n,
                    (Ok(()), false, Shift::Insert { n, .. }) => report.cols_inserted += n,
                    (Ok(()), false, Shift::Delete { n, .. }) => report.cols_deleted += n,
                }
            }
        }
    }
    // 3. Cells of inserted lines, at their final positions.
    for w in &plan.writes {
        if matches!((w.row, w.col), (Pos::At(_), Pos::At(_))) || refused.contains(&w.sheet) {
            continue;
        }
        let rows = plan.rows.get(&w.sheet).unwrap_or(&empty);
        let cols = plan.cols.get(&w.sheet).unwrap_or(&empty);
        let (r, c) = (final_pos(w.row, rows), final_pos(w.col, cols));
        write_cell(t, w.sheet, r, c, w, report);
    }
    // 4. Row and column formats and merged cells, at their final positions.
    for l in &plan.lines {
        if refused.contains(&l.sheet) {
            continue;
        }
        let shifts = if l.is_row { &plan.rows } else { &plan.cols };
        let at = final_pos(l.pos, shifts.get(&l.sheet).unwrap_or(&empty));
        set_line(t, l, at, report);
    }
    for m in &plan.merges {
        if refused.contains(&m.sheet) {
            continue;
        }
        let rows = plan.rows.get(&m.sheet).unwrap_or(&empty);
        let cols = plan.cols.get(&m.sheet).unwrap_or(&empty);
        let range = CellRange {
            start: CellAddress {
                row: final_pos(m.rows.0, rows),
                col: final_pos(m.cols.0, cols),
            },
            end: CellAddress {
                row: final_pos(m.rows.1, rows),
                col: final_pos(m.cols.1, cols),
            },
        };
        set_merge(t, m, range, report);
    }
    for a in &plan.dv_add {
        if refused.contains(&a.sheet) {
            continue;
        }
        let rows = plan.rows.get(&a.sheet).unwrap_or(&empty);
        let cols = plan.cols.get(&a.sheet).unwrap_or(&empty);
        let ranges: Vec<CellRange> = a
            .ranges
            .iter()
            .map(|&((r0, c0), (r1, c1))| CellRange {
                start: CellAddress {
                    row: final_pos(r0, rows),
                    col: final_pos(c0, cols),
                },
                end: CellAddress {
                    row: final_pos(r1, rows),
                    col: final_pos(c1, cols),
                },
            })
            .collect();
        set_validation_rule(t, a.sheet, &a.rule, ranges, report);
    }
    let edited: Vec<(u32, u32, u32)> = t.touched.iter().copied().collect();
    t.set_defer_stale(false);
    t.settle_deferred_stale(&edited);
    // 5. Sheets: renames, then deletions from the last index down.
    for (ti, name) in &plan.renames {
        if let Err(e) = rename_sheet(t, *ti as u32, name) {
            report.unmerged(Some(name), "sheetName");
            report.warn(format!("{name}: {e:?}"));
        }
    }
    let mut dels = plan.delete_sheets.clone();
    dels.sort_unstable_by(|a, b| b.cmp(a));
    for ti in dels {
        let name = t.sheets[ti].name.clone();
        if let Err(e) = delete_sheet(t, ti as u32) {
            report.unmerged(Some(&name), "sheetDeleted");
            report.warn(format!("{name}: {e:?}"));
        }
    }
    // 6. Sheets added here, then defined names (a name may belong to an added sheet).
    let mut added: HashMap<String, u32> = HashMap::new();
    if !plan.add_sheets.is_empty() {
        let before: std::collections::BTreeSet<_> = t.touched.iter().copied().collect();
        t.set_defer_stale(true);
        for &mi in &plan.add_sheets {
            if let Some(id) = add_sheet_from(t, m, mi, report) {
                added.insert(m.sheets[mi].name.clone(), id);
            }
        }
        let edited: Vec<(u32, u32, u32)> = t
            .touched
            .iter()
            .copied()
            .filter(|x| !before.contains(x))
            .collect();
        t.set_defer_stale(false);
        t.settle_deferred_stale(&edited);
    }
    for n in &plan.names {
        set_name(t, n, &added, report);
    }
    Ok(())
}

/// `rule` over `ranges` in `theirs`: the cells take exactly this rule, as `setDataValidation` does.
fn set_validation_rule(
    t: &mut XlsxHost,
    sheet: usize,
    rule: &DataValidation,
    ranges: Vec<CellRange>,
    report: &mut Report,
) {
    let si = sheet as u32;
    let Ok(s) = t.sheet(si) else { return };
    let name = s.name.clone();
    let rules = match without_validations(&s.data_validations, &ranges) {
        Ok(mut rules) => {
            rules.push(DataValidation {
                ranges,
                ..rule.clone()
            });
            rules
        }
        Err(_) => {
            report.unmerged(Some(&name), "dataValidations");
            return;
        }
    };
    if commit_validations(t, si, rules).is_ok() {
        report.validations += 1;
    } else {
        report.unmerged(Some(&name), "dataValidations");
    }
}

/// Add mine's sheet `mi` to `theirs` after the sheet it follows here: cells, formats, row and
/// column sizes, merged cells, validation, view and tab colour. Returns its new `sheetId`.
fn add_sheet_from(t: &mut XlsxHost, m: &XlsxHost, mi: usize, report: &mut Report) -> Option<u32> {
    let ms = &m.sheets[mi];
    let mut at = (0..mi)
        .rev()
        .find_map(|j| t.sheets.iter().position(|s| s.name == m.sheets[j].name))
        .map_or(0, |i| i + 1);
    let mut name = ms.name.clone();
    if validate_sheet_name(t, &name, None).is_some() {
        // Theirs has a sheet of this name: ours goes right after it, as `Name (2)`.
        if let Some(i) = t
            .sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(&ms.name))
        {
            at = at.max(i + 1);
        }
        let stem: String = ms.name.chars().take(26).collect();
        let Some(free) = (2..1000)
            .map(|n| format!("{stem} ({n})"))
            .find(|c| validate_sheet_name(t, c, None).is_none())
        else {
            report.unmerged(Some(&ms.name), "addedSheet");
            return None;
        };
        report.conflict(json!({
            "kind": "sheetAddedBothSides",
            "sheet": ms.name,
            "renamedTo": free,
            "kept": "both",
        }));
        name = free;
    }
    let active = t
        .sheets
        .get(t.workbook.active_sheet as usize)
        .map(|s| s.sheet_id);
    let idx = match add_sheet(t, Some(&name), Some(at as u32)) {
        Ok(i) => i,
        Err(e) => {
            report.unmerged(Some(&ms.name), "addedSheet");
            report.warn(format!("{}: {e:?}", ms.name));
            return None;
        }
    };
    if let Some(i) = active.and_then(|id| t.sheets.iter().position(|s| s.sheet_id == id)) {
        t.workbook.active_sheet = i as u32;
    }
    {
        let s = &mut t.sheets[idx as usize];
        s.view = ms.view.clone();
        s.format = ms.format.clone();
        s.default_row_height = ms.default_row_height;
        s.default_col_width = ms.default_col_width;
        s.state = ms.state;
        s.merges = ms.merges.clone();
        s.page_layout = ms.page_layout.clone();
    }
    let default_style = style_at(&m.workbook.styles, None);
    for c in &ms.cells {
        let style = style_of(m, ms, c.row, c.col);
        let has_content = content(Some(c)) != Content::Empty;
        if !has_content && style == default_style {
            continue;
        }
        let w = Write {
            sheet: idx as usize,
            row: Pos::At(c.row),
            col: Pos::At(c.col),
            content: has_content.then(|| Some(c.clone())),
            style: (style != default_style).then(|| style.clone()),
        };
        write_cell(t, idx as usize, c.row, c.col, &w, report);
    }
    for is_row in [true, false] {
        for i in lines_with_meta(ms, is_row) {
            let meta = if is_row {
                row_meta(m, ms, i)
            } else {
                col_meta(m, ms, i)
            };
            let l = LineSet {
                sheet: idx as usize,
                is_row,
                pos: Pos::At(i),
                meta,
            };
            set_line(t, &l, i, report);
        }
    }
    let (plain, ext): (Vec<_>, Vec<_>) = ms
        .data_validations
        .iter()
        .cloned()
        .partition(|r| !r.from_ext);
    if !ext.is_empty() {
        report.unmerged(Some(&name), "dataValidations");
    }
    if !plain.is_empty() {
        let n = plain.len();
        if commit_validations(t, idx, plain).is_ok() {
            report.validations += n;
        }
    }
    let color = m
        .tab_color_edits
        .get(&ms.sheet_id)
        .cloned()
        .or_else(|| m.tab_color_base.get(&ms.sheet_id).cloned().map(Some));
    if let Some(color) = color {
        let id = t.sheets[idx as usize].sheet_id;
        t.tab_color_edits.insert(id, color);
    }
    for (what, there) in [
        ("conditionalFormats", !ms.conditional_formats.is_empty()),
        ("notes", !ms.notes.is_empty()),
        ("hyperlinks", !ms.hyperlinks.is_empty()),
        ("drawings", !ms.drawings.is_empty()),
        ("tables", !ms.tables.is_empty()),
        ("autoFilter", ms.auto_filter.is_some()),
        ("sparklines", !ms.sparkline_groups.is_empty()),
        ("pivotTables", !ms.pivot_tables.is_empty()),
    ] {
        if there {
            report.unmerged(Some(&name), what);
        }
    }
    report.sheets_added += 1;
    Some(t.sheets[idx as usize].sheet_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_anchor_follows_the_nearest_earlier_line_that_survives_on_both_sides() {
        // Catches: a row inserted after a row the stored copy deleted landing at the top of the sheet.
        let mm = AxisMap {
            fwd: vec![Some(0), Some(1), Some(3)],
            back: vec![Some(0), Some(1), None, Some(2)],
            tail: 1,
        };
        let mt = AxisMap {
            fwd: vec![Some(0), None, Some(1)],
            back: vec![Some(0), Some(2)],
            tail: -1,
        };
        // Mine row 2 is new; mine row 1 is base row 1, which theirs deleted; base row 0 is theirs row 0.
        assert_eq!(insert_anchor(2, &mm, &mt), 1);
    }

    #[test]
    fn final_positions_apply_deletes_before_inserts_at_the_same_index() {
        // Catches: rows inserted where rows were deleted being removed again by the delete.
        let shifts = [Shift::Delete { at: 3, n: 2 }, Shift::Insert { at: 3, n: 1 }];
        assert_eq!(final_inserted(3, 0, &shifts), 3);
        assert_eq!(final_existing(5, &shifts), 4);
        assert_eq!(final_existing(2, &shifts), 2);
    }

    #[test]
    fn gap_pairing_keeps_an_edited_row_paired_beside_an_inserted_one() {
        // Catches: an inserted row taking the place of the edited row next to it.
        // a: [x, y]; b: [new, x', y] where x' shares a cell with x.
        let sim = |i: usize, j: usize| match (i, j) {
            (0, 1) => 2,
            (1, 2) => 3,
            _ => 0,
        };
        let m = align(&[10, 11], &[20, 21, 11], &sim);
        assert_eq!(m.fwd, vec![Some(1), Some(2)]);
        assert_eq!(m.back, vec![None, Some(0), Some(1)]);
    }
}
