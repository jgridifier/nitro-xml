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
//! - sheet renames and deletions made here.
//!
//! A cell both sides changed differently is a conflict: [`Prefer`] picks the side that wins, and
//! the report lists every conflict with all three values so the host can show them. Changes the
//! merge does not carry (a sheet added here, merged cells, column widths, conditional formats,
//! defined names and the like) are listed under `unmerged`, never dropped silently.

use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};

use super::cells::{clear_contents, ensure_cell, get_cell, prune_cell, set_style_id};
use super::host::XlsxHost;
use super::shift::{delete_columns, delete_rows, insert_columns, insert_rows};
use super::structure::{delete_sheet, rename_sheet};
use super::style_patch::intern_style;
use crate::address::column_label;
use crate::model::{ActiveWorksheet, CellStyle, DumpCell, DumpCellValue};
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
            report.unmerged(Some(&ms.name), "addedSheet");
        }
    }
    if format!("{:?}", b.workbook.defined_names) != format!("{:?}", m.workbook.defined_names) {
        report.unmerged(None, "definedNames");
    }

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

    apply(&mut t, theirs, &plan, &mut report)?;
    let bytes = if t.is_dirty() {
        crate::write::save_xlsx(&t, theirs)?
    } else {
        theirs.to_vec()
    };
    Ok(report.finish(bytes, "merged"))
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
        "mergedCells",
        format!("{:?}", b.merges),
        format!("{:?}", m.merges),
    );
    check(
        "columns",
        format!("{:?}", b.columns),
        format!("{:?}", m.columns),
    );
    check(
        "rowHeights",
        format!("{:?}", b.row_info),
        format!("{:?}", m.row_info),
    );
    check(
        "conditionalFormats",
        format!("{:?}", b.conditional_formats),
        format!("{:?}", m.conditional_formats),
    );
    check(
        "dataValidations",
        format!("{:?}", b.data_validations),
        format!("{:?}", m.data_validations),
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
#[derive(Debug, Clone, PartialEq)]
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
    // Columns: signature from (row, content); rows are taken as unmoved for the column pass.
    let col_sigs = |g: &HashMap<(u32, u32), Content>, n: u32| {
        let mut v = vec![0u64; n as usize];
        for (&(r, c), k) in g {
            v[c as usize] = v[c as usize].wrapping_add(hash_of((r, k)));
        }
        v
    };
    let mut by_col_b: HashMap<u32, Vec<(u32, &Content)>> = HashMap::new();
    for (&(r, c), k) in gb {
        by_col_b.entry(c).or_default().push((r, k));
    }
    let col_sim = |i: usize, j: usize| {
        by_col_b.get(&(i as u32)).map_or(0, |cells| {
            cells
                .iter()
                .filter(|(r, k)| go.get(&(*r, j as u32)) == Some(*k))
                .count() as u32
        })
    };
    let cols = align(&col_sigs(gb, cb), &col_sigs(go, co), &col_sim);
    // Rows: signature from (base column, content), so a column inserted on the other side does
    // not make every row look changed.
    let mut sig_b = vec![0u64; rb as usize];
    for (&(r, c), k) in gb {
        sig_b[r as usize] = sig_b[r as usize].wrapping_add(hash_of((c, k)));
    }
    let mut sig_o = vec![0u64; ro as usize];
    let mut by_row_o: BTreeMap<u32, Vec<(u32, &Content)>> = BTreeMap::new();
    for (&(r, c), k) in go {
        if let Some(bc) = cols.back(c) {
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
    if wrote_formula && theirs_shifted {
        report.warn(format!(
            "{name}: rows or columns moved in the stored copy; formulas carried from this copy keep their references as typed"
        ));
    }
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

fn apply(t: &mut XlsxHost, theirs: &[u8], plan: &Plan, report: &mut Report) -> Result<(), String> {
    t.set_defer_stale(true);
    let empty: Vec<Shift> = Vec::new();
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
    let edited: Vec<(u32, u32, u32)> = t.touched.iter().copied().collect();
    t.set_defer_stale(false);
    t.settle_deferred_stale(&edited);
    // 4. Sheets: renames, then deletions from the last index down.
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
    Ok(())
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
