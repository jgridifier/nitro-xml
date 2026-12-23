// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/formula/functions/criteria.ts; changes listed in PROVENANCE.md.
//! SUMIF / COUNTIF / AVERAGEIF / MAXIFS / MINIFS matching.
//! The criteria index in criteria-index.ts is an optimization; scanning is the same result.
#![allow(clippy::too_many_lines)]
#![allow(clippy::cognitive_complexity)]

use super::helpers::{make_criteria, numbers_of, scalar_of};
use super::host::CallCtx;
use super::ops::pick;
use super::value::{Area, ErrorCode, Fx, Matrix, Scalar, Value};
use std::sync::Arc;

const CLIP: i64 = 100_000;

#[derive(Clone)]
pub struct CriteriaPair {
    pub range: Value,
    pub criteria: Value,
}

pub struct Matches {
    pub values: Vec<Scalar>,
    pub blank_tail: f64,
    /// The numbers among `values`, taken once however many functions share this match.
    numbers: std::sync::OnceLock<Vec<f64>>,
}

impl Matches {
    /// The numbers among the matched cells, in order.
    pub fn numbers(&self) -> &[f64] {
        self.numbers.get_or_init(|| numbers_of(&self.values))
    }
}

fn area_of(value: &Value) -> Fx<Area> {
    let Value::Ref(reference) = value else {
        return Err(ErrorCode::Value);
    };
    if reference.areas.len() != 1 {
        return Err(ErrorCode::Value);
    }
    reference.areas.first().copied().ok_or(ErrorCode::Value)
}

fn shape_of(value: &Value) -> Fx<(i64, i64)> {
    match value {
        Value::Ref(reference) => {
            let area = area_of(value)?;
            let _ = reference;
            Ok((
                (area.end_row as i64 - area.start_row as i64 + 1).max(0),
                (area.end_col as i64 - area.start_col as i64 + 1).max(0),
            ))
        }
        Value::Matrix(matrix) => Ok((matrix.rows() as i64, matrix.cols() as i64)),
        Value::Scalar(_) => Ok((1, 1)),
        Value::Lambda(_) => Err(ErrorCode::Calc),
    }
}

fn read_block(ctx: &CallCtx<'_>, area: Area, rows: usize, cols: usize) -> Fx<Arc<Matrix>> {
    // Thousands of SUMIFS over one range read it once.
    if let Some(block) = ctx
        .host
        .read_block(area.sheet, area.start_row, area.start_col, rows, cols)
    {
        return Ok(block);
    }
    Matrix::build(rows, cols, |r, c| {
        Ok(ctx.read_cell(
            area.sheet,
            area.start_row + r as i32,
            area.start_col + c as i32,
        ))
    })
    .map(Arc::new)
}

/// The block every input is read as: the shared shape, clipped to the sheet's used cells when it is larger
/// than `CLIP` and every input is a range, and the cell count before clipping.
fn clipped_shape(ctx: &CallCtx<'_>, values: &[Value], same_shape: bool) -> Fx<(usize, usize, f64)> {
    let (mut rows, mut cols) = shape_of(values.first().unwrap_or(&Value::blank()))?;
    if same_shape {
        for value in values {
            let shape = shape_of(value)?;
            if shape.0 != rows || shape.1 != cols {
                return Err(ErrorCode::Value);
            }
        }
    }
    let total = rows as f64 * cols as f64;
    if total > CLIP as f64 && values.iter().all(|value| matches!(value, Value::Ref(_))) {
        let mut max_rows = 1i64;
        let mut max_cols = 1i64;
        for value in values {
            let area = area_of(value)?;
            let (bound_rows, bound_cols) = ctx.host.bounds(area.sheet);
            max_rows = max_rows.max(bound_rows as i64 - area.start_row as i64);
            max_cols = max_cols.max(bound_cols as i64 - area.start_col as i64);
        }
        rows = rows.min(max_rows).max(0);
        cols = cols.min(max_cols).max(0);
    }
    Ok((
        usize::try_from(rows).unwrap_or(0),
        usize::try_from(cols).unwrap_or(0),
        total,
    ))
}

fn shaped_matrices(
    ctx: &CallCtx<'_>,
    values: &[Value],
    same_shape: bool,
) -> Fx<(Vec<Arc<Matrix>>, f64, f64)> {
    let (rows_us, cols_us, total) = clipped_shape(ctx, values, same_shape)?;
    let mut matrices = Vec::with_capacity(values.len());
    for value in values {
        let matrix = if matches!(value, Value::Ref(_)) {
            read_block(ctx, area_of(value)?, rows_us, cols_us)?
        } else if let Value::Matrix(matrix) = value {
            Arc::new(matrix.clone())
        } else {
            Arc::new(Matrix::from_rows(vec![vec![scalar_of(value)?]]))
        };
        matrices.push(matrix);
    }
    Ok((matrices, total, (rows_us as f64) * (cols_us as f64)))
}

/// What a criteria match depends on, when every input is a single range of plain values the host keeps as a
/// block and every criterion is one value: 25,000 `SUMIFS` over one range with 400 different criteria match
/// 400 times. See [`memo_key`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct MatchKey {
    same_shape: bool,
    date1904: bool,
    rows: usize,
    cols: usize,
    /// The last area is `target` rather than a criteria range.
    has_target: bool,
    areas: Vec<(usize, i32, i32, i32, i32)>,
    criteria: Vec<CriterionKey>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum CriterionKey {
    Number(u64),
    Text(String),
    Bool(bool),
    Error(String),
    Blank,
}

/// `None` when any input could change while the run evaluates (a formula or a spill in a range, an array,
/// a criteria range), which is matched every time.
fn memo_key(
    ctx: &CallCtx<'_>,
    pairs: &[CriteriaPair],
    inputs: &[Value],
    same_shape: bool,
) -> Option<MatchKey> {
    let mut criteria = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let Value::Scalar(scalar) = &pair.criteria else {
            return None;
        };
        criteria.push(match scalar {
            Scalar::Number(n) => CriterionKey::Number(n.to_bits()),
            Scalar::Text(text) => CriterionKey::Text(text.clone()),
            Scalar::Bool(b) => CriterionKey::Bool(*b),
            Scalar::Error(code) => CriterionKey::Error(format!("{code:?}")),
            Scalar::Blank => CriterionKey::Blank,
        });
    }
    let (rows, cols, _) = clipped_shape(ctx, inputs, same_shape).ok()?;
    let mut areas = Vec::with_capacity(inputs.len());
    for value in inputs {
        let area = area_of(value).ok()?;
        ctx.host
            .read_block(area.sheet, area.start_row, area.start_col, rows, cols)?;
        areas.push((
            area.sheet,
            area.start_row,
            area.start_col,
            area.end_row,
            area.end_col,
        ));
    }
    Some(MatchKey {
        same_shape,
        date1904: ctx.date1904,
        rows,
        cols,
        has_target: inputs.len() > pairs.len(),
        areas,
        criteria,
    })
}

/// The cells of `target` (or of the last range) where every criterion holds, kept for the rest of the run when
/// the host keeps its ranges as blocks (see [`memo_key`]).
pub fn matching_cells(
    ctx: &CallCtx<'_>,
    pairs: &[CriteriaPair],
    target: Option<&Value>,
    same_shape: bool,
) -> Fx<Arc<Matches>> {
    let mut inputs: Vec<Value> = pairs.iter().map(|pair| pair.range.clone()).collect();
    if let Some(target) = target {
        inputs.push(target.clone());
    }
    let Some(key) = memo_key(ctx, pairs, &inputs, same_shape) else {
        return match_inputs(ctx, pairs, &inputs, same_shape).map(Arc::new);
    };
    if let Some(found) = ctx.host.kept_matches(&key) {
        return Ok(found);
    }
    let found = Arc::new(match_inputs(ctx, pairs, &inputs, same_shape)?);
    ctx.host.keep_matches(key, found.clone());
    Ok(found)
}

fn match_inputs(
    ctx: &CallCtx<'_>,
    pairs: &[CriteriaPair],
    inputs: &[Value],
    same_shape: bool,
) -> Fx<Matches> {
    let (matrices, total, block) = shaped_matrices(ctx, inputs, same_shape)?;
    let mut tests = Vec::with_capacity(pairs.len());
    for pair in pairs {
        tests.push(make_criteria(scalar_of(&pair.criteria)?, ctx.date1904));
    }
    let empty = Arc::new(Matrix::from_rows(vec![]));
    let values = matrices.last().unwrap_or(&empty);
    let first = matrices.first().unwrap_or(&empty);
    let mut out = Vec::new();
    for r in 0..first.rows() {
        for c in 0..first.cols() {
            let mut holds = true;
            for (index, test) in tests.iter().enumerate() {
                let matched = match matrices.get(index) {
                    Some(matrix) => test(matrix.get_ref(r, c)),
                    None => test(&Scalar::Blank),
                };
                if !matched {
                    holds = false;
                    break;
                }
            }
            if holds {
                out.push(values.get(r, c));
            }
        }
    }
    let blank_tail = if total > block && tests.iter().all(|test| test(&Scalar::Blank)) {
        total - block
    } else {
        0.0
    };
    Ok(Matches {
        values: out,
        blank_tail,
        numbers: std::sync::OnceLock::new(),
    })
}

pub fn criteria_pairs(args: &[Value], from: usize) -> Fx<Vec<CriteriaPair>> {
    if !(args.len() - from).is_multiple_of(2) {
        return Err(ErrorCode::Value);
    }
    let mut pairs = Vec::new();
    let mut i = from;
    while i < args.len() {
        pairs.push(CriteriaPair {
            range: args.get(i).cloned().unwrap_or_else(Value::blank),
            criteria: args.get(i + 1).cloned().unwrap_or_else(Value::blank),
        });
        i += 2;
    }
    Ok(pairs)
}

fn criteria_value(ctx: &CallCtx<'_>, value: &Value) -> Fx<Value> {
    if matches!(value, Value::Lambda(_)) {
        return Err(ErrorCode::Calc);
    }
    let mut current = value.clone();
    if let Value::Ref(reference) = &current {
        if reference.is_cell() {
            return Ok(Value::Scalar(ctx.to_scalar(&current)));
        }
        current = Value::Matrix(ctx.to_matrix(&current)?);
    }
    if let Value::Matrix(matrix) = &current {
        if matrix.rows() == 1 && matrix.cols() == 1 {
            return Ok(Value::Scalar(matrix.get(0, 0)));
        }
    }
    Ok(current)
}

pub fn lift_criteria(
    ctx: &CallCtx<'_>,
    pairs: &[CriteriaPair],
    mut func: impl FnMut(&[CriteriaPair]) -> Fx<Value>,
) -> Fx<Value> {
    let mut resolved = Vec::with_capacity(pairs.len());
    for pair in pairs {
        resolved.push(CriteriaPair {
            range: pair.range.clone(),
            criteria: criteria_value(ctx, &pair.criteria)?,
        });
    }
    let arrays: Vec<&Matrix> = resolved
        .iter()
        .filter_map(|pair| match &pair.criteria {
            Value::Matrix(matrix) => Some(matrix),
            _ => None,
        })
        .collect();
    if arrays.is_empty() {
        return func(&resolved);
    }
    let mut rows = 1usize;
    let mut cols = 1usize;
    for matrix in &arrays {
        rows = rows.max(matrix.rows());
        cols = cols.max(matrix.cols());
    }
    let built = Matrix::build(rows, cols, |r, c| {
        let one: Vec<CriteriaPair> = resolved
            .iter()
            .map(|pair| CriteriaPair {
                range: pair.range.clone(),
                criteria: match &pair.criteria {
                    Value::Matrix(matrix) => Value::Scalar(pick(matrix, r, c)),
                    other => other.clone(),
                },
            })
            .collect();
        match func(&one) {
            Ok(Value::Matrix(matrix)) => Ok(matrix.get(0, 0)),
            Ok(other) => match scalar_of(&other) {
                Ok(scalar) => Ok(scalar),
                Err(code) => Ok(Scalar::Error(code)),
            },
            Err(code) => Ok(Scalar::Error(code)),
        }
    })?;
    Ok(Value::Matrix(built))
}
