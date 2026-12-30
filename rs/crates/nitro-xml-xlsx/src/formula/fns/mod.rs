// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/formula/functions/registry.ts
// and src/core/xlsx/formula/call.ts; changes listed in PROVENANCE.md.
//! Formula functions. Math & Trig and Statistical are #73. Logical, text, information
//! and date & time are #74. Lookup & Reference (including dynamic arrays), Financial,
//! Engineering, and Database are #75. See `docs/formula-coverage.md`.

mod array;
mod coerce;
mod criteria;
mod database;
mod datetime;
mod dist;
mod engineering;
mod eval;
mod extra;
mod financial;
mod helpers;
mod host;
mod info;
mod logical;
mod lookup;
mod math;
mod ops;
mod spec;
mod stat;
mod stats_core;
mod text;
mod text_num;
mod value;

pub use criteria::{MatchKey, Matches};
pub use eval::{call_function, dump_fn_cases, evaluate_formula, evaluate_named, GridHost};
pub use host::{CallCtx, EvalHost};
use nitro_xml_opc::small_sort::SmallSort;
pub use spec::{param_kind, FuncKind, FunctionSpec, ParamKind};
pub use value::{Area, ErrorCode, LambdaValue, Matrix, RefValue, Scalar, Value};

/// Wall-clock serial of the function harness (2026-10-03 12:00), which `GridHost` reads and
/// `clock::pin_harness_clock` pins. The calc engine reads the live clock (`clock::now_serial`).
pub(crate) fn pinned_now_serial(date1904: bool) -> f64 {
    text_num::ymd_to_serial(2026, 10, 3, date1904).unwrap_or(0.0) + 0.5
}

use std::collections::HashMap;
use std::sync::OnceLock;

fn registry() -> &'static HashMap<String, FunctionSpec> {
    static REGISTRY: OnceLock<HashMap<String, FunctionSpec>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut map = HashMap::new();
        for spec in math::specs()
            .into_iter()
            .chain(stat::specs())
            .chain(logical::specs())
            .chain(text::specs())
            .chain(info::specs())
            .chain(datetime::specs())
            .chain(lookup::specs())
            .chain(array::specs())
            .chain(financial::specs())
            .chain(engineering::specs())
            .chain(database::specs())
            .chain(extra::specs())
        {
            map.insert(spec.name.to_ascii_uppercase(), spec);
        }
        map
    })
}

/// Upper-case function this crate implements.
pub fn get_function(name: &str) -> Option<&'static FunctionSpec> {
    registry().get(&name.to_ascii_uppercase())
}

/// Registered `(name, category)` pairs, sorted by name.
pub fn registered_functions() -> Vec<(&'static str, &'static str)> {
    let mut rows: Vec<(&'static str, &'static str)> = registry()
        .values()
        .map(|spec| (spec.name, spec.category))
        .collect();
    rows.small_sort_by_key(|row| row.0);
    rows
}
