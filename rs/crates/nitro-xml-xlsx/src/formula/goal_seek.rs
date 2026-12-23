// SPDX-License-Identifier: MIT
//! What-If Analysis > Goal Seek: the search for the input that brings a formula to a target (#1466).
//!
//! Excel walks towards the target and stops at its iteration settings, so it often leaves 99.97 for 100. This keeps
//! going until the formula is as close as a cell can show, and only gives up when no input it tries gets there.

/// Excel accepts an answer within 0.001 of the target; so does this, once it can't get closer.
const EXCEL_TOLERANCE: f64 = 0.001;
const STEPS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// The input that got closest.
    pub input: f64,
    /// What the formula gives with it.
    pub value: f64,
    /// Whether that is the target (within Excel's tolerance).
    pub reached: bool,
}

struct Search<F> {
    eval: F,
    target: f64,
    best: Option<(f64, f64)>,
    /// An input on each side of the target: `(input, value - target)`.
    below: Option<(f64, f64)>,
    above: Option<(f64, f64)>,
}

impl<F: FnMut(f64) -> Option<f64>> Search<F> {
    /// The formula's distance from the target at `x`; `None` when it gives an error or text there.
    fn at(&mut self, x: f64) -> Option<f64> {
        if !x.is_finite() {
            return None;
        }
        let value = (self.eval)(x).filter(|v| v.is_finite())?;
        let gap = value - self.target;
        if self
            .best
            .is_none_or(|(_, v)| gap.abs() < (v - self.target).abs())
        {
            self.best = Some((x, value));
        }
        let side = if gap < 0.0 {
            &mut self.below
        } else {
            &mut self.above
        };
        *side = Some((x, gap));
        Some(gap)
    }

    fn close(&self) -> bool {
        let scale = self.target.abs().max(1.0);
        self.best
            .is_some_and(|(_, v)| (v - self.target).abs() <= scale * 1e-13)
    }

    /// Secant steps from the current input; stops early once the target is between two inputs.
    fn secant(&mut self, start: f64) {
        let Some(mut f0) = self.at(start) else {
            return;
        };
        let mut x0 = start;
        let nudge = if start == 0.0 { 0.01 } else { start * 0.01 };
        let mut x1 = start + nudge;
        for _ in 0..STEPS {
            if self.close() || (self.below.is_some() && self.above.is_some()) {
                return;
            }
            let Some(f1) = self.at(x1) else {
                // Left where the formula works (a negative rate, a division by zero): half the step.
                x1 = x0 + (x1 - x0) / 2.0;
                if x1 == x0 {
                    return;
                }
                continue;
            };
            let slope = (f1 - f0) / (x1 - x0);
            let next = x1 - f1 / slope;
            if slope == 0.0 || !next.is_finite() {
                return;
            }
            (x0, f0, x1) = (x1, f1, next);
        }
    }

    /// Look further and further out on both sides for an input beyond the target.
    fn scan(&mut self, start: f64) {
        let mut step = start.abs().max(1.0) * 0.01;
        for _ in 0..STEPS {
            for x in [start + step, start - step] {
                self.at(x);
                if self.close() || (self.below.is_some() && self.above.is_some()) {
                    return;
                }
            }
            step *= 1.6;
        }
    }

    /// Close in between two inputs on either side of the target (Illinois false position, halved when it stalls).
    fn narrow(&mut self) {
        let (Some(mut lo), Some(mut hi)) = (self.below, self.above) else {
            return;
        };
        let mut last_side = 0i8;
        for i in 0..STEPS * 2 {
            if self.close() {
                return;
            }
            let mut x = lo.0 - lo.1 * (hi.0 - lo.0) / (hi.1 - lo.1);
            let between = |x: f64| x > lo.0.min(hi.0) && x < lo.0.max(hi.0);
            if i % 3 == 2 || !between(x) {
                x = lo.0 + (hi.0 - lo.0) / 2.0;
            }
            if !between(x) {
                return;
            }
            let Some(gap) = self.at(x) else {
                return;
            };
            if gap < 0.0 {
                lo = (x, gap);
                if last_side == -1 {
                    hi.1 /= 2.0;
                }
                last_side = -1;
            } else {
                hi = (x, gap);
                if last_side == 1 {
                    lo.1 /= 2.0;
                }
                last_side = 1;
            }
        }
    }
}

/// The input near `start` for which `eval` gives `target`. `None` when the formula has no number at `start`.
pub fn seek(start: f64, target: f64, eval: impl FnMut(f64) -> Option<f64>) -> Option<Found> {
    let mut search = Search {
        eval,
        target,
        best: None,
        below: None,
        above: None,
    };
    search.at(start)?;
    if !search.close() {
        search.secant(start);
    }
    if !search.close() && (search.below.is_none() || search.above.is_none()) {
        search.scan(start);
    }
    search.narrow();
    let (input, value) = search.best?;
    // 0.0499999999999998 is 0.05 with the search's own noise: take the short number when it is as good.
    let short: f64 = format!("{input:.10e}").parse().unwrap_or(input);
    let (input, value) = match (search.eval)(short) {
        Some(v)
            if (v - target).abs() <= (value - target).abs().max(target.abs().max(1.0) * 1e-9) =>
        {
            (short, v)
        }
        _ => (input, value),
    };
    Some(Found {
        input,
        value,
        reached: (value - target).abs() <= EXCEL_TOLERANCE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_finds_curves_kinks_and_says_when_there_is_no_answer() {
        // Catches: a search that only does straight lines, one that leaves the formula's domain (an error value) and
        // gives up, one that reports a miss as found, and search noise left in the answer cell.
        let line = seek(100.0, 1000.0, |x| Some(x * 12.0 - 200.0)).expect("number");
        assert!(line.reached && line.input == 100.0, "{line:?}");
        let loan = seek(0.08, -900.0, |r| {
            let m = r / 12.0;
            (r > 0.0).then(|| -200_000.0 * m / (1.0 - (1.0 + m).powi(-360)))
        })
        .expect("number");
        assert!(
            loan.reached && (loan.value + 900.0).abs() < 1e-6 && loan.input > 0.0,
            "{loan:?}"
        );
        let cube = seek(0.0, 27.0, |x| Some(x * x * x)).expect("number");
        assert!((cube.input - 3.0).abs() < 1e-9, "{cube:?}");
        let kink = seek(0.0, 50.0, |x| Some((x - 1_000.0).max(0.0))).expect("number");
        assert!(
            kink.reached && (kink.input - 1_050.0).abs() < 1e-6,
            "{kink:?}"
        );
        let never = seek(1.0, -5.0, |x| Some(x * x)).expect("number");
        assert!(!never.reached && never.value >= 0.0, "{never:?}");
        assert_eq!(seek(1.0, 5.0, |_| None), None);
    }
}
