// SPDX-License-Identifier: MIT
//! Results Excel is known to produce, run through the function harness.
//! Sources are Microsoft's function documentation examples unless a row says otherwise.
use nitro_xml_xlsx::formula::fns::dump_fn_cases;
use serde_json::{json, Value};

fn eval(formula: &str, cells: Value) -> Value {
    let out = dump_fn_cases(&json!([{ "formula": formula, "cells": cells }]));
    out[0]["rows"].clone()
}

fn close(got: &Value, want: &Value) -> bool {
    match (got.as_f64(), want.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-6 * b.abs().max(1.0),
        _ => got == want,
    }
}

fn check(rows: &[(&str, Value, Value)]) {
    for (formula, cells, want) in rows {
        let got = eval(formula, cells.clone());
        assert!(close(&got[0][0], want), "{formula}: got {got}, want {want}");
    }
}

#[test]
fn match_exact_does_not_binary_search_unsorted_data() {
    // Catches: MATCH(x, range, 0) treated as ascending (f64::signum(0.0) is 1.0), so exact
    // lookups on unsorted data returned the wrong row or a wildcard matched the neighbour.
    let names = json!({"A1": "apple", "A2": "Banana", "A3": "cherry"});
    let nums = json!({"A1": 30, "A2": 10, "A3": 20});
    check(&[
        ("=MATCH(\"b*\",A1:A3,0)", names.clone(), json!(2)),
        ("=MATCH(\"*e\",A1:A3,0)", names.clone(), json!(1)),
        ("=MATCH(\"c*\",A1:A3,0)", names, json!(3)),
        ("=MATCH(10,A1:A3,0)", nums.clone(), json!(2)),
        ("=MATCH(20,A1:A3,0)", nums.clone(), json!(3)),
        ("=MATCH(15,A1:A3,0)", nums, json!({"error": "#N/A"})),
    ]);
}

#[test]
fn bessel_functions_match_documented_values() {
    // Catches: Bessel integrals/series with wrong normalisation, sign or order handling.
    let none = json!({});
    check(&[
        ("=BESSELJ(1.9,2)", none.clone(), json!(0.329925829)),
        ("=BESSELI(1.5,1)", none.clone(), json!(0.981666428)),
        ("=BESSELK(1.5,1)", none.clone(), json!(0.277387804)),
        ("=BESSELY(2.5,1)", none.clone(), json!(0.145918138)),
        ("=BESSELY(1,0)", none.clone(), json!(0.088256964)),
        ("=BESSELJ(-2,3)", none.clone(), json!(-0.128943249)),
        ("=BESSELJ(0,0)", none.clone(), json!(1)),
        ("=BESSELJ(1,-1)", none.clone(), json!({"error": "#NUM!"})),
        ("=BESSELK(0,1)", none.clone(), json!({"error": "#NUM!"})),
        ("=BESSELY(0,1)", none, json!({"error": "#NUM!"})),
    ]);
}

#[test]
fn odd_coupon_and_french_depreciation_match_documented_values() {
    // Catches: odd first/last coupon quasi-period handling and the AMORDEGRC coefficient table.
    let none = json!({});
    check(&[
        (
            "=ODDFPRICE(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0785,0.0625,100,2,1)",
            none.clone(),
            json!(113.597717),
        ),
        (
            "=ODDFYIELD(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2009,3,1),0.0575,84.5,100,2,0)",
            none.clone(),
            json!(0.0772455),
        ),
        (
            "=ODDLPRICE(DATE(2008,2,7),DATE(2008,6,15),DATE(2007,10,15),0.0375,0.0405,100,2,0)",
            none.clone(),
            json!(99.878286),
        ),
        (
            "=ODDLYIELD(DATE(2008,4,20),DATE(2008,6,15),DATE(2007,12,24),0.0375,99.875,100,2,0)",
            none.clone(),
            json!(0.0451922),
        ),
        (
            "=ODDFPRICE(DATE(2008,11,11),DATE(2021,3,1),DATE(2008,10,15),DATE(2008,10,1),0.0785,0.0625,100,2,1)",
            none.clone(),
            json!({"error": "#NUM!"}),
        ),
        (
            "=AMORDEGRC(2400,DATE(2008,8,19),DATE(2008,12,31),300,1,0.15,1)",
            none,
            json!(776),
        ),
    ]);
}

#[test]
fn text_and_info_functions() {
    // Catches: BAHTTEXT irregular words (เอ็ด, ยี่สิบ, สิบ) and INFO answering machine-specific values.
    let none = json!({});
    check(&[
        (
            "=BAHTTEXT(1234)",
            none.clone(),
            json!("หนึ่งพันสองร้อยสามสิบสี่บาทถ้วน"),
        ),
        ("=BAHTTEXT(21.5)", none.clone(), json!("ยี่สิบเอ็ดบาทห้าสิบสตางค์")),
        ("=BAHTTEXT(11)", none.clone(), json!("สิบเอ็ดบาทถ้วน")),
        ("=BAHTTEXT(0)", none.clone(), json!("ศูนย์บาทถ้วน")),
        ("=ASC(\"Abc\")", none.clone(), json!("Abc")),
        (
            "=PHONETIC(A1:A2)",
            json!({"A1": "ab", "A2": "cd"}),
            json!("abcd"),
        ),
        ("=INFO(\"release\")", none.clone(), json!("16.0")),
        ("=INFO(\"nope\")", none, json!({"error": "#VALUE!"})),
    ]);
}
