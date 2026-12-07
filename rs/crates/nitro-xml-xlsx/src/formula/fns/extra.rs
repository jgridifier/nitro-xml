// SPDX-License-Identifier: MIT
//! Excel functions the upstream catalog does not have: the four Bessel functions, the odd-coupon
//! bond functions, `AMORDEGRC`, `BAHTTEXT`, `ASC` / `DBCS` / `PHONETIC` and `INFO`.
//!
//! Semantics follow Microsoft's function documentation; the doc examples are the tests.
#![allow(clippy::many_single_char_names)]
#![allow(clippy::too_many_lines)]

use std::f64::consts::PI;

use super::coerce::{finite, to_text};
use super::datetime::{add_months, days360, serial_arg, year_frac};
use super::financial::solve;
use super::helpers::{int_of, num, omitted, scalar_of, str_of};
use super::host::CallCtx;
use super::spec::{gen_spec, num_spec, FunctionSpec, ParamKind};
use super::text_num::{days_in_month, serial_to_ymd};
use super::value::{ErrorCode, Fx, Scalar, Value, VisitKind};

// ---------------------------------------------------------------------------------------------
// Bessel functions
// ---------------------------------------------------------------------------------------------

fn bessel_order(a: &[f64]) -> Fx<(f64, u32)> {
    let n = a[1].trunc();
    if !(0.0..=1.0e6).contains(&n) {
        return Err(ErrorCode::Num);
    }
    Ok((a[0], n as u32))
}

/// `x^2/4 <= n + 1` keeps the power series free of cancellation.
fn series_ok(x: f64, n: u32) -> bool {
    x * x / 4.0 <= f64::from(n) + 1.0
}

/// `sum_k sign^k (x/2)^(2k+n) / (k! (k+n)!)`, `sign` is -1 for J and +1 for I.
fn bessel_series(x: f64, n: u32, sign: f64) -> f64 {
    let half = x / 2.0;
    let mut term = 1.0;
    for i in 1..=n {
        term *= half / f64::from(i);
    }
    let mut sum = term;
    let mut k = 1.0;
    while k < 500.0 {
        term *= sign * half * half / (k * (k + f64::from(n)));
        sum += term;
        if term.abs() < sum.abs() * 1e-17 {
            break;
        }
        k += 1.0;
    }
    sum
}

/// Mean over a full period of a smooth periodic integrand converges geometrically.
fn periodic_mean(points: usize, f: impl Fn(f64) -> f64) -> f64 {
    let mut sum = 0.0;
    for k in 0..points {
        sum += f(2.0 * PI * (k as f64) / (points as f64));
    }
    sum / points as f64
}

fn bessel_j(x: f64, n: u32) -> f64 {
    if series_ok(x, n) {
        return bessel_series(x, n, -1.0);
    }
    let points = (2.0 * (x.abs() + f64::from(n))) as usize + 64;
    periodic_mean(points.min(4_000_000), |t| {
        (f64::from(n) * t - x * t.sin()).cos()
    })
}

fn bessel_i(x: f64, n: u32) -> f64 {
    if x.abs() <= 30.0 || series_ok(x, n) {
        return bessel_series(x, n, 1.0);
    }
    let points = (2.0 * (x.abs() + f64::from(n))) as usize + 64;
    periodic_mean(points.min(4_000_000), |t| {
        (x * t.cos()).exp() * (f64::from(n) * t).cos()
    })
}

/// Composite Simpson rule with an even number of panels.
fn simpson(a: f64, b: f64, panels: usize, f: impl Fn(f64) -> f64) -> f64 {
    let panels = panels + usize::from(!panels.is_multiple_of(2));
    let h = (b - a) / panels as f64;
    let mut sum = f(a) + f(b);
    for i in 1..panels {
        let w = if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += w * f(a + h * i as f64);
    }
    sum * h / 3.0
}

/// Upper limit where `exponent(t)` has fallen 45 e-folds below its peak.
fn tail_limit(exponent: impl Fn(f64) -> f64) -> f64 {
    let mut t = 0.0;
    let mut peak = f64::NEG_INFINITY;
    while t < 800.0 {
        let e = exponent(t);
        peak = peak.max(e);
        if t > 0.5 && e < peak - 45.0 {
            break;
        }
        t += 0.1;
    }
    t
}

fn bessel_k(x: f64, n: u32) -> f64 {
    let order = f64::from(n);
    // K_n(x) = integral_0^inf exp(-x cosh t) cosh(n t) dt
    let limit = tail_limit(|t| order * t - x * t.cosh());
    let panels = ((limit / 0.0005) as usize).clamp(2000, 400_000);
    simpson(0.0, limit, panels, |t| {
        (-x * t.cosh()).exp() * (order * t).cosh()
    })
}

fn bessel_y(x: f64, n: u32) -> f64 {
    let order = f64::from(n);
    // Y_n(x) = 1/pi int_0^pi sin(x sin t - n t) dt
    //        - 1/pi int_0^inf (e^(n t) + (-1)^n e^(-n t)) e^(-x sinh t) dt
    let first_panels = ((200.0 * (x + order)) as usize).clamp(4000, 400_000);
    let first = simpson(0.0, PI, first_panels, |t| (x * t.sin() - order * t).sin());
    let limit = tail_limit(|t| order * t - x * t.sinh());
    let panels = ((limit / 0.0005) as usize).clamp(2000, 400_000);
    let sign = if n.is_multiple_of(2) { 1.0 } else { -1.0 };
    let second = simpson(0.0, limit, panels, |t| {
        ((order * t).exp() + sign * (-order * t).exp()) * (-x * t.sinh()).exp()
    });
    (first - second) / PI
}

fn fn_besselj(a: &[f64]) -> Fx<f64> {
    let (x, n) = bessel_order(a)?;
    finite(bessel_j(x, n))
}

fn fn_besseli(a: &[f64]) -> Fx<f64> {
    let (x, n) = bessel_order(a)?;
    finite(bessel_i(x, n))
}

fn fn_besselk(a: &[f64]) -> Fx<f64> {
    let (x, n) = bessel_order(a)?;
    if x <= 0.0 {
        return Err(ErrorCode::Num);
    }
    finite(bessel_k(x, n))
}

fn fn_bessely(a: &[f64]) -> Fx<f64> {
    let (x, n) = bessel_order(a)?;
    if x <= 0.0 {
        return Err(ErrorCode::Num);
    }
    finite(bessel_y(x, n))
}

// ---------------------------------------------------------------------------------------------
// AMORDEGRC and the odd-coupon bond functions
// ---------------------------------------------------------------------------------------------

fn fn_amordegrc(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let cost = num(ctx, &args[0])?;
    let purchase = serial_arg(ctx, &args[1])?.floor();
    let first_period = serial_arg(ctx, &args[2])?.floor();
    let salvage = num(ctx, &args[3])?;
    let period = num(ctx, &args[4])?.trunc();
    let rate = num(ctx, &args[5])?;
    let basis = if omitted(args, 6) {
        0
    } else {
        int_of(ctx, &args[6])? as i32
    };
    if cost <= 0.0
        || salvage < 0.0
        || salvage > cost
        || rate <= 0.0
        || period < 0.0
        || !matches!(basis, 0 | 1 | 3 | 4)
        || purchase > first_period
    {
        return Err(ErrorCode::Num);
    }
    let life = 1.0 / rate;
    let coefficient = if life < 3.0 {
        1.0
    } else if life < 5.0 {
        1.5
    } else if life <= 6.0 {
        2.0
    } else {
        2.5
    };
    let rate = rate * coefficient;
    let round = |n: f64| (n + 0.5).floor();
    let mut charge =
        round(year_frac(purchase, first_period, f64::from(basis), ctx.date1904)? * rate * cost);
    let mut cost = cost - charge;
    let mut rest = cost - salvage;
    let mut n = 0.0;
    while n < period {
        charge = round(rate * cost);
        rest -= charge;
        if rest < 0.0 {
            return Ok(Value::number(if period - n <= 1.0 {
                round(cost * 0.5)
            } else {
                0.0
            }));
        }
        cost -= charge;
        n += 1.0;
    }
    Ok(Value::number(finite(charge)?))
}

/// Day counting for one basis (`0..=4`).
struct Count {
    basis: i32,
    frequency: f64,
    date1904: bool,
}

impl Count {
    fn days(&self, a: f64, b: f64) -> f64 {
        match self.basis {
            0 => days360(a, b, false, self.date1904),
            4 => days360(a, b, true, self.date1904),
            _ => b - a,
        }
    }

    /// Length `E` of the regular coupon period `start..end`.
    fn period(&self, start: f64, end: f64) -> f64 {
        match self.basis {
            1 => end - start,
            3 => 365.0 / self.frequency,
            _ => 360.0 / self.frequency,
        }
    }
}

fn is_month_end(serial: f64, date1904: bool) -> bool {
    let d = serial_to_ymd(serial, date1904);
    d.day == days_in_month(d.year, d.month)
}

fn odd_basis(ctx: &CallCtx<'_>, args: &[Value], index: usize) -> Fx<i32> {
    if omitted(args, index) {
        return Ok(0);
    }
    let basis = int_of(ctx, &args[index])?;
    if (0.0..=4.0).contains(&basis) {
        Ok(basis as i32)
    } else {
        Err(ErrorCode::Num)
    }
}

fn date_arg(ctx: &CallCtx<'_>, value: &Value) -> Fx<f64> {
    Ok(serial_arg(ctx, value)?.floor())
}

fn check_frequency(frequency: f64) -> Fx<()> {
    if matches!(frequency, 1.0 | 2.0 | 4.0) {
        Ok(())
    } else {
        Err(ErrorCode::Num)
    }
}

/// Everything about an odd first coupon that does not depend on the yield.
struct OddFirst {
    coupons: f64,
    frequency: f64,
    redemption: f64,
    coupon: f64,
    /// Fractional periods from settlement to the first coupon.
    to_first: f64,
    /// Fractional periods of the odd first coupon.
    odd: f64,
    /// Fractional periods accrued from issue to settlement.
    accrued: f64,
}

impl OddFirst {
    fn price(&self, yld: f64) -> f64 {
        let step = 1.0 + yld / self.frequency;
        let mut price = self.redemption / step.powf(self.coupons - 1.0 + self.to_first)
            + self.coupon * self.odd / step.powf(self.to_first);
        let mut k = 2.0;
        while k <= self.coupons {
            price += self.coupon / step.powf(k - 1.0 + self.to_first);
            k += 1.0;
        }
        price - self.coupon * self.accrued
    }
}

#[allow(clippy::too_many_arguments)]
fn odd_first(
    ctx: &CallCtx<'_>,
    settlement: f64,
    maturity: f64,
    issue: f64,
    first: f64,
    rate: f64,
    redemption: f64,
    frequency: f64,
    basis: i32,
) -> Fx<OddFirst> {
    if !(maturity > first && first > settlement && settlement > issue)
        || rate < 0.0
        || redemption <= 0.0
    {
        return Err(ErrorCode::Num);
    }
    check_frequency(frequency)?;
    let count = Count {
        basis,
        frequency,
        date1904: ctx.date1904,
    };
    let months = 12.0 / frequency;
    let month_end = is_month_end(first, ctx.date1904);
    // Quasi coupon dates back from the first coupon until one is on or before issue.
    let mut quasi = vec![first];
    while *quasi.last().unwrap_or(&first) > issue {
        if quasi.len() > 10_000 {
            return Err(ErrorCode::Num);
        }
        let step = quasi.len() as f64;
        quasi.push(add_months(first, -months * step, ctx.date1904, month_end)?);
    }
    let (mut odd, mut accrued, mut to_first) = (0.0, 0.0, 0.0);
    for pair in quasi.windows(2) {
        let (late, early) = (pair[0], pair[1]);
        let length = count.period(early, late);
        let start = issue.max(early);
        odd += count.days(start, late) / length;
        let stop = settlement.min(late);
        if stop > start {
            accrued += count.days(start, stop) / length;
        }
        let from = settlement.max(early);
        if late > from {
            to_first += count.days(from, late) / length;
        }
    }
    let mut coupons = 0.0;
    loop {
        let date = add_months(first, months * coupons, ctx.date1904, month_end)?;
        if date > maturity {
            break;
        }
        coupons += 1.0;
        if coupons > 100_000.0 {
            return Err(ErrorCode::Num);
        }
    }
    Ok(OddFirst {
        coupons,
        frequency,
        redemption,
        coupon: 100.0 * rate / frequency,
        to_first,
        odd,
        accrued,
    })
}

struct OddArgs {
    settlement: f64,
    maturity: f64,
    anchor: f64,
    first: f64,
    rate: f64,
    third: f64,
    redemption: f64,
    frequency: f64,
    basis: i32,
}

fn odd_first_args(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<OddArgs> {
    Ok(OddArgs {
        settlement: date_arg(ctx, &args[0])?,
        maturity: date_arg(ctx, &args[1])?,
        anchor: date_arg(ctx, &args[2])?,
        first: date_arg(ctx, &args[3])?,
        rate: num(ctx, &args[4])?,
        third: num(ctx, &args[5])?,
        redemption: num(ctx, &args[6])?,
        frequency: int_of(ctx, &args[7])?,
        basis: odd_basis(ctx, args, 8)?,
    })
}

fn fn_oddfprice(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let a = odd_first_args(ctx, args)?;
    if a.third < 0.0 {
        return Err(ErrorCode::Num);
    }
    let bond = odd_first(
        ctx,
        a.settlement,
        a.maturity,
        a.anchor,
        a.first,
        a.rate,
        a.redemption,
        a.frequency,
        a.basis,
    )?;
    Ok(Value::number(finite(bond.price(a.third))?))
}

fn fn_oddfyield(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let a = odd_first_args(ctx, args)?;
    if a.third <= 0.0 {
        return Err(ErrorCode::Num);
    }
    let bond = odd_first(
        ctx,
        a.settlement,
        a.maturity,
        a.anchor,
        a.first,
        a.rate,
        a.redemption,
        a.frequency,
        a.basis,
    )?;
    let guess = if a.rate == 0.0 { 0.05 } else { a.rate };
    Ok(Value::number(finite(solve(
        |y| bond.price(y) - a.third,
        guess,
    )?)?))
}

/// Sums over the quasi coupon periods of an odd last coupon, in periods.
struct OddLast {
    redemption: f64,
    coupon: f64,
    frequency: f64,
    /// `sum DC/NL`: the odd period in regular periods.
    odd: f64,
    /// `sum A/NL`: accrued interest in regular periods.
    accrued: f64,
    /// `sum DSC/NL`: settlement to maturity in regular periods.
    to_maturity: f64,
}

fn odd_last(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<(OddLast, f64)> {
    let settlement = date_arg(ctx, &args[0])?;
    let maturity = date_arg(ctx, &args[1])?;
    let last = date_arg(ctx, &args[2])?;
    let rate = num(ctx, &args[3])?;
    let third = num(ctx, &args[4])?;
    let redemption = num(ctx, &args[5])?;
    let frequency = int_of(ctx, &args[6])?;
    let basis = odd_basis(ctx, args, 7)?;
    if !(maturity > settlement && settlement > last) || rate < 0.0 || redemption <= 0.0 {
        return Err(ErrorCode::Num);
    }
    check_frequency(frequency)?;
    let count = Count {
        basis,
        frequency,
        date1904: ctx.date1904,
    };
    let months = 12.0 / frequency;
    let month_end = is_month_end(last, ctx.date1904);
    let (mut odd, mut accrued, mut to_maturity) = (0.0, 0.0, 0.0);
    let mut start = last;
    let mut step = 1.0;
    while start < maturity {
        if step > 10_000.0 {
            return Err(ErrorCode::Num);
        }
        let end = add_months(last, months * step, ctx.date1904, month_end)?;
        let length = count.period(start, end);
        let stop = maturity.min(end);
        odd += count.days(start, stop) / length;
        if settlement > start {
            accrued += count.days(start, settlement.min(end)) / length;
        }
        let from = settlement.max(start);
        if stop > from {
            to_maturity += count.days(from, stop) / length;
        }
        start = end;
        step += 1.0;
    }
    Ok((
        OddLast {
            redemption,
            coupon: 100.0 * rate / frequency,
            frequency,
            odd,
            accrued,
            to_maturity,
        },
        third,
    ))
}

fn fn_oddlprice(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let (bond, yld) = odd_last(ctx, args)?;
    if yld < 0.0 {
        return Err(ErrorCode::Num);
    }
    let price = (bond.redemption + bond.coupon * bond.odd)
        / (1.0 + yld / bond.frequency * bond.to_maturity)
        - bond.coupon * bond.accrued;
    Ok(Value::number(finite(price)?))
}

fn fn_oddlyield(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let (bond, price) = odd_last(ctx, args)?;
    if price <= 0.0 {
        return Err(ErrorCode::Num);
    }
    let growth = (bond.redemption + bond.coupon * bond.odd) / (price + bond.coupon * bond.accrued);
    Ok(Value::number(finite(
        (growth - 1.0) * bond.frequency / bond.to_maturity,
    )?))
}

// ---------------------------------------------------------------------------------------------
// Text: BAHTTEXT, ASC, DBCS, PHONETIC
// ---------------------------------------------------------------------------------------------

const THAI_DIGITS: [&str; 10] = [
    "ศูนย์",
    "หนึ่ง",
    "สอง",
    "สาม",
    "สี่",
    "ห้า",
    "หก",
    "เจ็ด",
    "แปด",
    "เก้า",
];
const THAI_PLACES: [&str; 6] = ["", "สิบ", "ร้อย", "พัน", "หมื่น", "แสน"];

/// Thai words for `0 < n < 1_000_000`.
fn thai_below_million(n: u64, after_millions: bool) -> String {
    let digits: Vec<u64> = n.to_string().bytes().map(|b| u64::from(b - b'0')).collect();
    let mut out = String::new();
    for (i, &d) in digits.iter().enumerate() {
        let place = digits.len() - 1 - i;
        if d == 0 {
            continue;
        }
        match (place, d) {
            (1, 1) => {}
            (1, 2) => out.push_str("ยี่"),
            (0, 1) if digits.len() > 1 || after_millions => out.push_str("เอ็ด"),
            _ => out.push_str(THAI_DIGITS[d as usize]),
        }
        out.push_str(THAI_PLACES[place]);
    }
    out
}

fn thai_number(n: u64) -> String {
    if n == 0 {
        return THAI_DIGITS[0].to_owned();
    }
    let high = n / 1_000_000;
    let low = n % 1_000_000;
    let mut out = String::new();
    if high > 0 {
        out.push_str(&thai_number(high));
        out.push_str("ล้าน");
    }
    if low > 0 {
        out.push_str(&thai_below_million(low, high > 0));
    }
    out
}

fn fn_bahttext(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let value = num(ctx, &args[0])?;
    if !value.is_finite() || value.abs() >= 1e15 {
        return Err(ErrorCode::Value);
    }
    let satang_total = (value.abs() * 100.0 + 0.5).floor() as u64;
    let baht = satang_total / 100;
    let satang = satang_total % 100;
    let mut out = String::new();
    if value < 0.0 && satang_total > 0 {
        out.push_str("ลบ");
    }
    out.push_str(&thai_number(baht));
    out.push_str("บาท");
    if satang == 0 {
        out.push_str("ถ้วน");
    } else {
        out.push_str(&thai_number(satang));
        out.push_str("สตางค์");
    }
    Ok(Value::Scalar(Scalar::Text(out)))
}

/// `ASC` and `DBCS` convert between full and half width only when Excel has a double-byte
/// language installed. Every other Excel returns the text unchanged, and so do we.
fn fn_text_identity(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    Ok(Value::Scalar(Scalar::Text(str_of(ctx, &args[0])?)))
}

/// Without furigana data the phonetic text of a cell is the text of the cell.
fn fn_phonetic(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let mut out = String::new();
    let mut failure: Option<ErrorCode> = None;
    ctx.for_each(&args[0], &mut |scalar: &Scalar, _kind: VisitKind| {
        if failure.is_some() {
            return;
        }
        match to_text(scalar) {
            Ok(text) => out.push_str(&text),
            Err(code) => failure = Some(code),
        }
    });
    match failure {
        Some(code) => Err(code),
        None => Ok(Value::Scalar(Scalar::Text(out))),
    }
}

// ---------------------------------------------------------------------------------------------
// INFO
// ---------------------------------------------------------------------------------------------

/// `INFO` answers only what is the same on every machine. Paths and memory counters are `#N/A`
/// (Excel itself returns `#N/A` for the memory ones since 2007).
fn fn_info(ctx: &CallCtx<'_>, args: &[Value]) -> Fx<Value> {
    let kind = match scalar_of(&args[0])? {
        Scalar::Error(code) => return Err(code),
        scalar => to_text(&scalar)?.to_ascii_lowercase(),
    };
    let text = |s: &str| Ok(Value::Scalar(Scalar::Text(s.to_owned())));
    match kind.as_str() {
        "release" => text("16.0"),
        "system" => text("pcdos"),
        "osversion" => text("Windows (32-bit) NT 10.00"),
        "recalc" => text("Automatic"),
        "origin" => text("$A:$A$1"),
        "numfile" => Ok(Value::number(ctx.host.sheet_count() as f64)),
        "directory" | "memavail" | "memused" | "totmem" => Err(ErrorCode::Na),
        _ => Err(ErrorCode::Value),
    }
}

pub(super) fn specs() -> Vec<FunctionSpec> {
    const ENG: &str = "Engineering";
    const FIN: &str = "Financial";
    const TXT: &str = "Text";
    const ANY: &[ParamKind] = &[ParamKind::Any];
    vec![
        num_spec("BESSELJ", ENG, "BESSELJ(x, n)", "The Bessel function Jn(x).", 2, 2, &[], fn_besselj),
        num_spec("BESSELI", ENG, "BESSELI(x, n)", "The modified Bessel function In(x).", 2, 2, &[], fn_besseli),
        num_spec("BESSELK", ENG, "BESSELK(x, n)", "The modified Bessel function Kn(x).", 2, 2, &[], fn_besselk),
        num_spec("BESSELY", ENG, "BESSELY(x, n)", "The Bessel function Yn(x).", 2, 2, &[], fn_bessely),
        gen_spec("AMORDEGRC", FIN, "AMORDEGRC(cost, date_purchased, first_period, salvage, period, rate, [basis])", "Depreciation for each accounting period using the French degressive coefficient.", 6, 7, &[], false, fn_amordegrc),
        gen_spec("ODDFPRICE", FIN, "ODDFPRICE(settlement, maturity, issue, first_coupon, rate, yld, redemption, frequency, [basis])", "The price per 100 of a security with an odd first period.", 8, 9, &[], false, fn_oddfprice),
        gen_spec("ODDFYIELD", FIN, "ODDFYIELD(settlement, maturity, issue, first_coupon, rate, pr, redemption, frequency, [basis])", "The yield of a security with an odd first period.", 8, 9, &[], false, fn_oddfyield),
        gen_spec("ODDLPRICE", FIN, "ODDLPRICE(settlement, maturity, last_interest, rate, yld, redemption, frequency, [basis])", "The price per 100 of a security with an odd last period.", 7, 8, &[], false, fn_oddlprice),
        gen_spec("ODDLYIELD", FIN, "ODDLYIELD(settlement, maturity, last_interest, rate, pr, redemption, frequency, [basis])", "The yield of a security with an odd last period.", 7, 8, &[], false, fn_oddlyield),
        gen_spec("BAHTTEXT", TXT, "BAHTTEXT(number)", "A number as Thai text with the baht suffix.", 1, 1, &[], false, fn_bahttext),
        gen_spec("ASC", TXT, "ASC(text)", "Converts full-width characters to half-width (unchanged without a double-byte language).", 1, 1, &[], false, fn_text_identity),
        gen_spec("DBCS", TXT, "DBCS(text)", "Converts half-width characters to full-width (unchanged without a double-byte language).", 1, 1, &[], false, fn_text_identity),
        gen_spec("PHONETIC", TXT, "PHONETIC(reference)", "The phonetic text of a reference.", 1, 1, ANY, false, fn_phonetic),
        gen_spec("INFO", "Information", "INFO(type_text)", "Information about the operating environment.", 1, 1, &[], false, fn_info),
    ]
}
